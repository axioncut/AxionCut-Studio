//! Origin-verified Loopback Web-Preview & Review-Inspector Server (`127.0.0.1:7842`).
//!
//! Security guarantees (Review H3):
//! - Loopback-only binding (`127.0.0.1`)
//! - Strict `Origin` header validation against Cross-Site WebSocket Hijacking (CSWSH)
//! - 64-hex-char session token delivered in first WS handshake frame & `X-AetherCut-Token` header
//!   (never exposed in URL query parameters!)
//! - Binary 20-byte header + lossless QOI frame stream (< 25 ms pause/scrub) for 100% Firefox stability.

use crate::admin_config::{
    self, AdminConfig, AiModelProfile, KEEP_SECRET_SENTINEL,
};
use crate::ai_director;
use crate::app_paths;
use crate::model_downloader::{self, ModelDownloadManager};
use crate::recent_projects::{self, RecentProjectsData};
use aethercut_gpu::ColorGradeParams;
use aethercut_inference::Transcript;
use aethercut_ingest::detect_retakes;
use aethercut_ir::{
    Animatable, AudioBusId, BlendMode, ClipAudioDsp, ClipAudioSpec, ColorBranch, FrameRate,
    Keyframe, SidechainDuckConfig, TICKS_PER_MS, Tick, TrackKind, TransitionKind, TransitionSpec,
};
use aethercut_keyer::{ChromaKeyParams, DiagViewMode};
use aethercut_mcp::{AetherEngine, ExportPresetOptions};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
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
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

type AudioMixCacheEntry = (u64, f32, Vec<u8>);
type WsRenderTask = tokio::task::JoinHandle<(Tick, anyhow::Result<(u32, u32, Vec<u8>)>)>;

#[derive(Clone)]
pub struct WebState {
    pub engine: Arc<AetherEngine>,
    pub session_token: String,
    pub port: u16,
    pub thumb_cache: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    pub waveform_cache: Arc<Mutex<HashMap<String, Vec<f32>>>>,
    pub audio_mix_cache: Arc<Mutex<Option<AudioMixCacheEntry>>>,
    pub admin_config: Arc<Mutex<AdminConfig>>,
    pub admin_config_path: PathBuf,
    pub recent_projects: Arc<Mutex<RecentProjectsData>>,
    pub recent_projects_path: PathBuf,
    pub cached_capabilities: Arc<Mutex<Option<aethercut_mcp::SystemCapabilities>>>,
    pub model_downloads: ModelDownloadManager,
}

impl WebState {
    pub fn new(engine: Arc<AetherEngine>, port: u16) -> Self {
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let data_dir = app_paths::resolve_data_dir();
        let admin_config_path = data_dir.join("aethercut.admin.json");
        let admin_config = admin_config::load_or_default(&admin_config_path);
        let recent_projects_path = data_dir.join("aethercut.recent.json");
        let mut recent_data = recent_projects::load_recent(&recent_projects_path);
        if let Some(p) = engine.project_path() {
            let doc = engine.project_snapshot();
            recent_projects::record_project(&recent_projects_path, &mut recent_data, &doc, &p);
        }
        Self {
            engine,
            session_token: token,
            port,
            thumb_cache: Arc::new(Mutex::new(HashMap::new())),
            waveform_cache: Arc::new(Mutex::new(HashMap::new())),
            audio_mix_cache: Arc::new(Mutex::new(None)),
            admin_config: Arc::new(Mutex::new(admin_config)),
            admin_config_path,
            recent_projects: Arc::new(Mutex::new(recent_data)),
            recent_projects_path,
            cached_capabilities: Arc::new(Mutex::new(None)),
            model_downloads: ModelDownloadManager::new(),
        }
    }

    pub fn record_active_project_recent(&self) {
        if let Some(p) = self.engine.project_path() {
            let doc = self.engine.project_snapshot();
            let mut guard = self.recent_projects.lock().unwrap_or_else(|e| e.into_inner());
            recent_projects::record_project(&self.recent_projects_path, &mut guard, &doc, &p);
        }
    }

    /// Enforce strict loopback Same-Origin policy to block CSWSH / CSRF from malicious websites.
    pub fn is_allowed_origin(&self, headers: &HeaderMap) -> bool {
        let allowed_ip = format!("http://127.0.0.1:{}", self.port);
        let allowed_lh = format!("http://localhost:{}", self.port);

        // Block cross-site browser fetches even when Origin is omitted (GET /api/bootstrap, etc.)
        if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
            && !matches!(sfs, "same-origin" | "none")
        {
            return false;
        }
        if let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok())
            && !referer.starts_with(&allowed_ip)
            && !referer.starts_with(&allowed_lh)
        {
            return false;
        }
        let Some(origin_val) = headers.get(header::ORIGIN) else {
            // Same-origin non-CORS browser navigations / local curl omit Origin header
            return true;
        };
        let Ok(origin) = origin_val.to_str() else {
            return false;
        };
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
        .route("/api/audio/mix", get(api_audio_mix))
        .route("/api/timeline/move", post(api_timeline_move))
        .route("/api/timeline/trim", post(api_timeline_trim))
        .route("/api/timeline/split", post(api_timeline_split))
        .route("/api/timeline/delete", post(api_timeline_delete))
        .route("/api/timeline/place", post(api_timeline_place))
        .route("/api/track/add", post(api_track_add))
        .route("/api/track/delete", post(api_track_delete))
        .route("/api/track/mute", post(api_track_mute))
        .route("/api/track/solo", post(api_track_solo))
        .route(
            "/api/media/upload",
            post(api_media_upload).layer(DefaultBodyLimit::max(512 * 1024 * 1024)),
        )
        .route("/api/media/import_path", post(api_media_import_path))
        .route("/api/clip/transform", post(api_clip_transform))
        .route("/api/project/undo", post(api_project_undo))
        .route("/api/project/redo", post(api_project_redo))
        .route("/api/project/list", get(api_project_list))
        .route("/api/project/new", post(api_project_new))
        .route("/api/project/open", post(api_project_open))
        .route("/api/project/save", post(api_project_save))
        .route("/api/project/save_as", post(api_project_save_as))
        .route("/api/project/browse_open", post(api_project_browse_open))
        .route("/api/project/browse_save", post(api_project_browse_save))
        .route("/api/project/duplicate", post(api_project_duplicate))
        .route("/api/project/rename", post(api_project_rename))
        .route("/api/project/pin", post(api_project_pin))
        .route("/api/project/remove_recent", post(api_project_remove_recent))
        .route("/api/project/delete_file", post(api_project_delete_file))
        .route("/api/project/reveal", post(api_project_reveal))
        .route("/api/project/archive", post(api_project_archive))
        .route("/api/fs/list", get(api_fs_list))
        .route("/api/fs/mkdir", post(api_fs_mkdir))
        .route("/api/clip/properties", post(api_clip_properties))
        .route("/api/clip/keyframes", post(api_clip_keyframes))
        .route("/api/clip/audio", post(api_clip_audio_editor))
        .route("/api/audio/mixer", get(api_audio_mixer))
        .route("/api/audio/bus", post(api_audio_bus))
        .route("/api/audio/bus_ducking", post(api_audio_bus_ducking))
        .route("/api/audio/master", post(api_audio_master))
        .route("/api/audio/master/analyze", get(api_audio_master_analyze))
        .route("/api/audio/master/auto", post(api_audio_master_auto))
        .route("/api/audio/master/config", post(api_audio_master_config))
        .route("/api/audio/clip_analyze", get(api_audio_clip_analyze))
        .route("/api/audio/clip_normalize", post(api_audio_clip_normalize))
        .route("/api/audio/clip_remove_silences", post(api_audio_clip_remove_silences))
        .route("/api/ai/status", get(api_ai_status))
        .route("/api/ai/chat", post(api_ai_chat))
        .route("/api/comments", get(api_list_comments).post(api_add_comment))
        .route("/api/comments/{id}/resolve", post(api_resolve_comment))
        .route("/api/branch/checkout", post(api_checkout_branch))
        .route("/api/lint", get(api_lint))
        .route("/api/chroma/prescan", post(api_chroma_prescan))
        .route("/api/chroma/preview", post(api_chroma_preview))
        .route("/api/chroma/commit", post(api_chroma_commit))
        .route("/api/color/preview", post(api_color_preview))
        .route("/api/color/commit", post(api_color_commit))
        .route("/api/fx/toggle", post(api_fx_toggle))
        .route("/api/fx/remove", post(api_fx_remove))
        .route("/api/export/start", post(api_export_start))
        .route("/api/export/status/{job_id}", get(api_export_status))
        .route("/api/export/cancel/{job_id}", post(api_export_cancel))
        .route("/api/export/download/{job_id}", get(api_export_download))
        .route("/api/export/chapters", get(api_export_chapters))
        .route("/api/export/sidecars", post(api_export_sidecars))
        .route("/api/sync/analyze", post(api_sync_analyze))
        .route("/api/sync/apply", post(api_sync_apply))
        .route(
            "/api/admin/config",
            get(api_admin_get_config).post(api_admin_save_config),
        )
        .route("/api/admin/reset", post(api_admin_reset_config))
        .route("/api/admin/test_provider", post(api_admin_test_provider))
        .route("/api/admin/models/download", post(api_admin_model_download))
        .route("/api/admin/models/downloads", get(api_admin_model_downloads))
        .route(
            "/api/admin/models/download/{job_id}/cancel",
            post(api_admin_model_download_cancel),
        )
        .route("/api/admin/models/verify", post(api_admin_model_verify))
        .route("/api/admin/models/delete", post(api_admin_model_delete))
        .route("/api/transcript", get(api_transcript_get))
        .route("/api/transcript/run", post(api_transcript_run))
        .route("/api/transcript/update", post(api_transcript_update))
        .route("/api/transcript/download", get(api_transcript_download))
        .route("/api/transcript/karaoke", post(api_transcript_karaoke))
        .route("/api/transcript/cut_retakes", post(api_transcript_cut_retakes))
        .route(
            "/api/transcript/remove_silences",
            post(api_transcript_remove_silences),
        )
        .route("/ws", get(ws_handler))
        .with_state(state);

    api.fallback_service(ServeDir::new(static_dist_dir).append_index_html_on_directories(true))
}

pub async fn run_web_inspector(
    engine: Arc<AetherEngine>,
    port: u16,
    static_dist_dir: PathBuf,
) -> anyhow::Result<()> {
    let std_listener = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))?;
    run_web_inspector_with_listener(engine, std_listener, static_dist_dir, None).await
}

pub async fn run_web_inspector_with_listener(
    engine: Arc<AetherEngine>,
    std_listener: std::net::TcpListener,
    static_dist_dir: PathBuf,
    on_bound: Option<Box<dyn FnOnce(u16) + Send>>,
) -> anyhow::Result<()> {
    std_listener.set_nonblocking(true)?;
    let listener = tokio::net::TcpListener::from_std(std_listener)?;
    let bound_port = listener.local_addr()?.port();
    let state = WebState::new(engine, bound_port);
    let router = build_router(state, static_dist_dir);
    eprintln!("[AetherCut] Studio Web-UI bereit unter http://127.0.0.1:{bound_port}/");
    if let Some(cb) = on_bound {
        cb(bound_port);
    }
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
    let project_path = st
        .engine
        .project_path()
        .map(|p| p.to_string_lossy().into_owned());
    Json(json!({
        "name": doc.name,
        "revision_id": doc.revision_id,
        "project_path": project_path,
        "canvas": doc.canvas,
        "audio_buses": doc.audio_buses,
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
    if let Some(cached) = st.thumb_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&cache_key).cloned() {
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
            let mut cache = st.thumb_cache.lock().unwrap_or_else(|e| e.into_inner());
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
    if let Some(peaks) = st.waveform_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&cache_key).cloned() {
        return Json(json!({ "asset_id": q.asset_id, "peaks": peaks })).into_response();
    }

    let eng = st.engine.clone();
    let aid = q.asset_id.clone();
    match tokio::task::spawn_blocking(move || eng.render_asset_waveform_peaks(&aid, bins)).await {
        Ok(Ok(peaks)) => {
            let mut cache = st.waveform_cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 128 {
                cache.clear();
            }
            cache.insert(cache_key, peaks.clone());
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
struct TrackSoloReq {
    track_id: String,
}

async fn api_track_solo(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TrackSoloReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.track_toggle_solo(&body.track_id) {
        Ok(summary) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(summary).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioMixQuery {
    #[serde(default)]
    bypass_master: Option<u8>,
}

async fn api_audio_mix(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<AudioMixQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bypass_master = q.bypass_master.unwrap_or(0) != 0;
    let current_rev = st.engine.project_snapshot().revision_id;
    if !bypass_master
        && let Some((cached_rev, peak_db, wav)) = st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && *cached_rev == current_rev
    {
        return (
            [
                (header::CONTENT_TYPE, "audio/wav".to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (
                    header::HeaderName::from_static("x-aethercut-revision"),
                    cached_rev.to_string(),
                ),
                (
                    header::HeaderName::from_static("x-aethercut-peak-dbfs"),
                    format!("{peak_db:.2}"),
                ),
            ],
            wav.clone(),
        )
            .into_response();
    }

    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.render_timeline_audio_wav_ab(bypass_master)).await {
        Ok(Ok((rev, report, wav))) => {
            if !bypass_master {
                *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((rev, report.peak_dbfs, wav.clone()));
            }
            (
                [
                    (header::CONTENT_TYPE, "audio/wav".to_string()),
                    (header::CACHE_CONTROL, "no-store".to_string()),
                    (
                        header::HeaderName::from_static("x-aethercut-revision"),
                        rev.to_string(),
                    ),
                    (
                        header::HeaderName::from_static("x-aethercut-peak-dbfs"),
                        format!("{:.2}", report.peak_dbfs),
                    ),
                ],
                wav,
            )
                .into_response()
        }
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AddTrackReq {
    kind: String,
    #[serde(default)]
    name: Option<String>,
}

async fn api_track_add(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AddTrackReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let kind = match body.kind.to_ascii_lowercase().as_str() {
        "audio" => TrackKind::Audio,
        "graphics_native" => TrackKind::GraphicsNative,
        "graphics_web" => TrackKind::GraphicsWeb,
        "adjustment" => TrackKind::Adjustment,
        _ => TrackKind::Video,
    };
    match st.engine.track_add(kind, body.name) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct DeleteTrackReq {
    track_id: String,
}

async fn api_track_delete(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<DeleteTrackReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.track_remove(&body.track_id) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sanitize_upload_filename(raw: &str) -> String {
    let decoded = percent_decode_lossy(raw);
    let base = decoded
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("upload.bin");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "upload.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_color_branch_opt(raw: Option<&str>) -> Option<ColorBranch> {
    match raw?.to_ascii_lowercase().as_str() {
        "graphics" => Some(ColorBranch::Graphics),
        "camera" => Some(ColorBranch::Camera),
        _ => None,
    }
}

async fn api_media_upload(
    State(st): State<WebState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    if body.is_empty() {
        return (StatusCode::BAD_REQUEST, "Leere Datei hochgeladen").into_response();
    }
    let raw_name = headers
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("media.bin");
    let safe_name = sanitize_upload_filename(raw_name);
    let color_branch = parse_color_branch_opt(
        headers
            .get("x-color-branch")
            .and_then(|v| v.to_str().ok()),
    );
    let auto_place = headers
        .get("x-auto-place")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let target_track = headers
        .get("x-target-track")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let timeline_start: Tick = headers
        .get("x-timeline-start")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Tick>().ok())
        .unwrap_or(0)
        .max(0);

    let base_dir = st
        .engine
        .project_dir()
        .unwrap_or_else(app_paths::resolve_data_dir)
        .join("imported_media");

    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        std::fs::create_dir_all(&base_dir)?;
        let mut dest = base_dir.join(&safe_name);
        if dest.exists() {
            let stem = dest
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("media")
                .to_string();
            let ext = dest
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_default();
            let short_id = &Uuid::new_v4().simple().to_string()[..6];
            dest = base_dir.join(format!("{stem}_{short_id}{ext}"));
        }
        std::fs::write(&dest, &body)?;
        let mut imported = match eng.media_import_auto(&dest, color_branch) {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&dest);
                return Err(e);
            }
        };
        let asset_id = imported["asset_id"].as_str().unwrap_or("").to_string();
        let kind_str = imported["probed"]["asset"]["kind"]
            .as_str()
            .unwrap_or("video")
            .to_string();

        if auto_place && !asset_id.is_empty() {
            let is_audio = kind_str.eq_ignore_ascii_case("audio");
            let track_id = if let Some(tid) = target_track {
                tid
            } else {
                let doc = eng.project_snapshot();
                if let Some(existing) = doc
                    .tracks
                    .iter()
                    .find(|t| matches!(t.kind, TrackKind::Audio) == is_audio)
                {
                    existing.id.clone()
                } else {
                    let added = eng.track_add(
                        if is_audio {
                            TrackKind::Audio
                        } else {
                            TrackKind::Video
                        },
                        None,
                    )?;
                    added["track_id"].as_str().unwrap_or("v1").to_string()
                }
            };
            let _ = eng.timeline_place_asset(&track_id, &asset_id, timeline_start, None)?;
            imported["placed_track_id"] = json!(track_id);
        }
        Ok(imported)
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ImportPathReq {
    path: String,
    #[serde(default)]
    color_branch: Option<String>,
    #[serde(default)]
    auto_place: bool,
    #[serde(default)]
    target_track_id: Option<String>,
    #[serde(default)]
    timeline_start: Tick,
}

async fn api_media_import_path(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ImportPathReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let path = PathBuf::from(body.path.trim().trim_matches('"'));
    if !path.exists() {
        return (
            StatusCode::BAD_REQUEST,
            format!("Datei nicht gefunden: {}", path.display()),
        )
            .into_response();
    }
    let color_branch = parse_color_branch_opt(body.color_branch.as_deref());
    let eng = st.engine.clone();
    let auto_place = body.auto_place;
    let target_track = body.target_track_id;
    let timeline_start = body.timeline_start.max(0);
    match tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let mut imported = eng.media_import_auto(&path, color_branch)?;
        let asset_id = imported["asset_id"].as_str().unwrap_or("").to_string();
        let kind_str = imported["probed"]["asset"]["kind"]
            .as_str()
            .unwrap_or("video")
            .to_string();
        if auto_place && !asset_id.is_empty() {
            let is_audio = kind_str.eq_ignore_ascii_case("audio");
            let track_id = if let Some(tid) = target_track {
                tid
            } else {
                let doc = eng.project_snapshot();
                if let Some(existing) = doc
                    .tracks
                    .iter()
                    .find(|t| matches!(t.kind, TrackKind::Audio) == is_audio)
                {
                    existing.id.clone()
                } else {
                    let added = eng.track_add(
                        if is_audio {
                            TrackKind::Audio
                        } else {
                            TrackKind::Video
                        },
                        None,
                    )?;
                    added["track_id"].as_str().unwrap_or("v1").to_string()
                }
            };
            let _ = eng.timeline_place_asset(&track_id, &asset_id, timeline_start, None)?;
            imported["placed_track_id"] = json!(track_id);
        }
        Ok(imported)
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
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
    let eng = st.engine.clone();
    let aid = body.asset_id;
    let tick = body.tick;
    match tokio::task::spawn_blocking(move || eng.media_scan_greenscreen(&aid, tick)).await {
        Ok(Ok(scan)) => Json(scan).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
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

#[derive(Deserialize)]
struct ColorPreviewReq {
    tick: Tick,
    clip_id: String,
    params: ColorGradeParams,
    #[serde(default)]
    max_w: Option<u32>,
}

async fn api_color_preview(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ColorPreviewReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    let tick = body.tick;
    let clip_id = body.clip_id;
    let params = body.params;
    let max_w = body.max_w;
    match tokio::task::spawn_blocking(move || {
        eng.render_color_preview_qoi(tick, &clip_id, &params, max_w)
    })
    .await
    {
        Ok(Ok((_w, _h, scopes, qoi))) => {
            let scopes_json = serde_json::to_string(&scopes).unwrap_or_else(|_| "{}".into());
            (
                [
                    (header::CONTENT_TYPE, "image/qoi".to_string()),
                    (
                        header::HeaderName::from_static("x-aethercut-scopes"),
                        scopes_json,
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
struct ColorCommitReq {
    clip_id: String,
    params: ColorGradeParams,
}

async fn api_color_commit(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ColorCommitReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.fx_set_color_grade(&body.clip_id, &body.params) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct FxToggleReq {
    clip_id: String,
    node_id: String,
    enabled: bool,
}

async fn api_fx_toggle(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<FxToggleReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st
        .engine
        .fx_toggle_node(&body.clip_id, &body.node_id, body.enabled)
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct FxRemoveReq {
    clip_id: String,
    node_id: String,
}

async fn api_fx_remove(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<FxRemoveReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.fx_remove_node(&body.clip_id, &body.node_id) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ExportStartReq {
    #[serde(default)]
    filename: Option<String>,
    #[serde(default = "default_video_bitrate_mbps")]
    video_bitrate_mbps: f32,
    #[serde(default = "default_audio_bitrate_kbps")]
    audio_bitrate_kbps: u32,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    fps_num: Option<u32>,
    #[serde(default)]
    fps_den: Option<u32>,
    #[serde(default)]
    reframe_mode: Option<String>,
}

fn default_video_bitrate_mbps() -> f32 {
    8.0
}
fn default_audio_bitrate_kbps() -> u32 {
    192
}

fn resolve_export_preset_options(body: &ExportStartReq) -> ExportPresetOptions {
    let (pw, ph, pfps, preframe) = match body.preset.as_deref().unwrap_or("project") {
        "youtube_1080p" => (Some(1920), Some(1080), Some(FrameRate::FPS_30), "cover"),
        "youtube_4k" => (Some(3840), Some(2160), Some(FrameRate::FPS_30), "cover"),
        "reels_9x16" => (Some(1080), Some(1920), Some(FrameRate::FPS_30), "cover"),
        "square_1x1" => (Some(1080), Some(1080), Some(FrameRate::FPS_30), "cover"),
        "web_720p" => (Some(1280), Some(720), Some(FrameRate::FPS_30), "cover"),
        _ => (None, None, None, "cover"),
    };
    let target_width = body.width.or(pw);
    let target_height = body.height.or(ph);
    let target_fps = match (body.fps_num, body.fps_den) {
        (Some(n), Some(d)) if n > 0 && d > 0 => Some(FrameRate { num: n, den: d }),
        (Some(n), None) if n > 0 => Some(FrameRate { num: n, den: 1 }),
        _ => pfps,
    };
    let reframe_mode = body
        .reframe_mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(preframe)
        .to_string();
    ExportPresetOptions {
        target_width,
        target_height,
        target_fps,
        reframe_mode,
    }
}

async fn api_export_start(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ExportStartReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let raw_name = body
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("aethercut_export.mp4");
    let mut safe = sanitize_upload_filename(raw_name);
    if !safe.to_ascii_lowercase().ends_with(".mp4") {
        safe.push_str(".mp4");
    }
    let out_dir = st
        .engine
        .project_dir()
        .unwrap_or_else(app_paths::resolve_data_dir)
        .join("exports");
    let out_path = out_dir.join(safe);
    let v_bps = ((body.video_bitrate_mbps.clamp(1.0, 50.0)) * 1_000_000.0) as u64;
    let a_bps = (body.audio_bitrate_kbps.clamp(96, 384) as u64) * 1_000;
    let opts = resolve_export_preset_options(&body);

    match st
        .engine
        .export_video_async_with_options(out_path, v_bps, a_bps, opts)
    {
        Ok(info) => Json(info).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_export_status(
    State(st): State<WebState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.job_status(&job_id) {
        Some(info) => Json(info).into_response(),
        None => (StatusCode::NOT_FOUND, "Unbekannter Export-Job").into_response(),
    }
}

async fn api_export_cancel(
    State(st): State<WebState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let ok = st.engine.job_cancel(&job_id);
    Json(json!({ "cancelled": ok })).into_response()
}

async fn api_export_download(
    State(st): State<WebState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let Some(info) = st.engine.job_status(&job_id) else {
        return (StatusCode::NOT_FOUND, "Unbekannter Export-Job").into_response();
    };
    let path = PathBuf::from(&info.output_path);
    let raw_fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("aethercut_export.mp4");
    let fname: String = raw_fname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
        .collect();
    let safe_fname = if fname.trim().is_empty() {
        "aethercut_export.mp4".to_string()
    } else {
        fname
    };
    let mut serve_req = axum::http::Request::new(axum::body::Body::empty());
    if let Some(range) = headers.get(header::RANGE) {
        serve_req.headers_mut().insert(header::RANGE, range.clone());
    }
    match ServeFile::new(&path).try_call(serve_req).await {
        Ok(mut resp) => {
            if let Ok(ct) = axum::http::HeaderValue::from_str("video/mp4") {
                resp.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            if let Ok(cd) = axum::http::HeaderValue::from_str(&format!(
                "attachment; filename=\"{safe_fname}\""
            )) {
                resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
            }
            resp.into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

fn build_admin_payload(st: &WebState, cfg: &AdminConfig) -> serde_json::Value {
    let view = admin_config::build_masked_view(cfg, &st.admin_config_path);
    let doc = st.engine.project_snapshot();
    let caps = {
        let mut guard = st
            .cached_capabilities
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = st.engine.system_capabilities().ok();
        }
        guard.clone()
    };
    let gpu_name = caps
        .as_ref()
        .map(|c| c.gpu.name.clone())
        .unwrap_or_else(|| "Unbekannte GPU".into());
    let gpu_backend = caps
        .as_ref()
        .map(|c| c.gpu.backend.clone())
        .unwrap_or_else(|| "wgpu".into());
    let vram_mb = caps.as_ref().map(|c| c.vram_budget_mb).unwrap_or(3400);
    let enc_str = caps
        .as_ref()
        .map(|c| {
            format!(
                "{} + {}",
                c.encoders_1080p30.video_encoder, c.encoders_1080p30.audio_encoder
            )
        })
        .unwrap_or_else(|| "h264_mf + aac_mf".into());

    json!({
        "config": view,
        "system": {
            "version": env!("CARGO_PKG_VERSION"),
            "gpu_name": gpu_name,
            "gpu_backend": gpu_backend,
            "active_vram_budget_mb": vram_mb,
            "detected_encoders": enc_str,
            "active_project": doc.name,
            "revision_id": doc.revision_id,
            "lgpl_clean": true,
        }
    })
}

async fn api_admin_get_config(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_clone = st.clone();
    match tokio::task::spawn_blocking(move || {
        let cfg = st_clone.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        build_admin_payload(&st_clone, &cfg)
    })
    .await
    {
        Ok(val) => Json(val).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_admin_save_config(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(incoming): Json<AdminConfig>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_clone = st.clone();
    match tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let merged = {
            let mut guard = st_clone.admin_config.lock().unwrap_or_else(|e| e.into_inner());
            let next = admin_config::merge_preserving_secrets(&guard, incoming);
            admin_config::save_atomic(&next, &st_clone.admin_config_path)?;
            *guard = next.clone();
            next
        };
        Ok(build_admin_payload(&st_clone, &merged))
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_admin_reset_config(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_clone = st.clone();
    match tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let fresh = AdminConfig::default();
        admin_config::save_atomic(&fresh, &st_clone.admin_config_path)?;
        *st_clone.admin_config.lock().unwrap_or_else(|e| e.into_inner()) = fresh.clone();
        Ok(build_admin_payload(&st_clone, &fresh))
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct TestProviderReq {
    profile: AiModelProfile,
}

async fn api_admin_test_provider(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TestProviderReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_clone = st.clone();
    let mut profile = body.profile;
    match tokio::task::spawn_blocking(move || {
        let cfg = st_clone.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if profile.api_key == KEEP_SECRET_SENTINEL {
            if let Some(prev) = cfg.models.iter().find(|p| p.id == profile.id) {
                profile.api_key = prev.api_key.clone();
            } else {
                profile.api_key.clear();
            }
        }
        admin_config::test_provider_connection(&cfg, &profile)
    })
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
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
    // First message MUST authenticate with session_token within 5s (never in URL!)
    let auth_frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.recv()).await;
    let authed = match auth_frame {
        Ok(Some(Ok(Message::Text(txt)))) => serde_json::from_str::<serde_json::Value>(&txt)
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
    let mut render_task: Option<WsRenderTask> = None;

    loop {
        if render_task.is_none()
            && let Some((tick, max_w)) = pending_seek.take() {
                let eng = st.engine.clone();
                render_task = Some(tokio::task::spawn_blocking(move || {
                    (tick, eng.render_preview_qoi_bytes(tick, max_w))
                }));
            }

        tokio::select! {
            biased;
            maybe_msg = socket.recv() => {
                match maybe_msg {
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt)
                            && v["type"].as_str() == Some("seek") {
                                let tick = v["tick"].as_i64().unwrap_or(0).max(0) as Tick;
                                let max_w = v["max_w"].as_u64().map(|w| w as u32);
                                pending_seek = Some((tick, max_w));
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

// ============================================================================
// Studio UI v4 APIs: Project Manager, Clip Transitions/Blend/Audio,
// Fairlight EBU R128 Audio Mixer & Live AI Director
// ============================================================================

async fn api_project_list(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_bg = st.clone();
    match tokio::task::spawn_blocking(move || build_project_list_json(&st_bg)).await {
        Ok(val) => Json(val).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn build_project_list_json(st: &WebState) -> serde_json::Value {
    st.record_active_project_recent();

    let doc = st.engine.project_snapshot();
    let current_path_norm = st
        .engine
        .project_path()
        .map(|p| recent_projects::normalize_path_string(&p));
    let current_lower = current_path_norm.as_deref().map(|s| s.to_lowercase());
    let broadcast = st
        .admin_config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .broadcast
        .clone();

    let clip_count: usize = doc.tracks.iter().map(|t| t.clips.len()).sum();
    let duration_sec = (doc.total_duration_ticks() as f64) / (aethercut_ir::TICKS_PER_SEC as f64);
    let current_info = json!({
        "name": doc.name,
        "path": current_path_norm,
        "revision_id": doc.revision_id,
        "width": doc.canvas.width,
        "height": doc.canvas.height,
        "fps_num": doc.canvas.fps.num,
        "fps_den": doc.canvas.fps.den,
        "duration_sec": duration_sec,
        "track_count": doc.tracks.len(),
        "clip_count": clip_count,
        "asset_count": doc.assets.len(),
        "exists": current_path_norm.as_deref().is_some_and(|p| std::path::Path::new(p).exists()),
    });

    // 1. Persisted recent projects (excluding currently active one; pinned first, then newest)
    let recent_snapshot = st
        .recent_projects
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut seen_paths = std::collections::HashSet::new();
    if let Some(ref cl) = current_lower {
        seen_paths.insert(cl.clone());
    }

    let mut recent_previous: Vec<recent_projects::InspectedProjectInfo> = Vec::new();
    for entry in &recent_snapshot.entries {
        let lower = entry.path.to_lowercase();
        if !seen_paths.insert(lower) {
            continue;
        }
        recent_previous.push(recent_projects::enrich_recent_entry(entry));
    }
    recent_previous.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.last_opened_unix.cmp(&a.last_opened_unix))
    });

    // 2. Auto-discover additional project JSON files on disk (data_dir/projects, demo_output/, current dir)
    let data_dir = app_paths::resolve_data_dir();
    let mut scan_dirs: Vec<PathBuf> = vec![data_dir.join("projects"), data_dir.join("demo_output")];
    if let Some(dir) = st.engine.project_dir()
        && !scan_dirs.contains(&dir)
    {
        scan_dirs.insert(0, dir);
    }
    let mut discovered: Vec<recent_projects::InspectedProjectInfo> = Vec::new();
    for dir in scan_dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let fname = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                if fname.contains("admin")
                    || fname.contains("recent")
                    || fname.contains("package")
                    || fname.contains("tsconfig")
                {
                    continue;
                }
                let norm = recent_projects::normalize_path_string(&p);
                if !seen_paths.insert(norm.to_lowercase()) {
                    continue;
                }
                if let Some(info) = recent_projects::inspect_project_file(&p, false, 0) {
                    discovered.push(info);
                }
            }
        }
    }
    discovered.sort_by_key(|a| std::cmp::Reverse(a.modified_unix));

    // Legacy combined list for backwards compatibility
    let mut projects_compat: Vec<serde_json::Value> = Vec::new();
    if let Some(ref cur) = current_path_norm {
        projects_compat.push(json!({ "name": doc.name, "path": cur, "current": true }));
    }
    for r in &recent_previous {
        projects_compat.push(json!({ "name": r.name, "path": r.path, "current": false }));
    }
    for d in &discovered {
        projects_compat.push(json!({ "name": d.name, "path": d.path, "current": false }));
    }

    json!({
        "current_path": current_path_norm,
        "current": current_info,
        "recent_previous": recent_previous,
        "discovered": discovered,
        "projects": projects_compat,
        "defaults": {
            "fps": broadcast.default_fps,
            "target_lufs": broadcast.target_lufs,
            "output_colorspace": broadcast.output_colorspace,
        }
    })
}

#[derive(Deserialize)]
struct ProjectNewBody {
    name: String,
    #[serde(default = "default_w")]
    width: u32,
    #[serde(default = "default_h")]
    height: u32,
    #[serde(default = "default_fps_num")]
    fps_num: u32,
    #[serde(default = "default_fps_den")]
    fps_den: u32,
    #[serde(default)]
    save_path: Option<String>,
}

fn default_w() -> u32 {
    1920
}
fn default_h() -> u32 {
    1080
}
fn default_fps_num() -> u32 {
    30
}
fn default_fps_den() -> u32 {
    1
}

async fn api_project_new(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectNewBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let name = if body.name.trim().is_empty() {
        "Neues AetherCut Projekt".to_string()
    } else {
        body.name.trim().to_string()
    };
    let fps = FrameRate {
        num: body.fps_num.clamp(1, 240),
        den: body.fps_den.max(1),
    };
    let lufs = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).broadcast.target_lufs;
    let save_path = body
        .save_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let safe: String = name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
                .collect();
            Some(
                app_paths::resolve_data_dir()
                    .join("projects")
                    .join(format!("{safe}.aethercut.json")),
            )
        });

    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.project_create_studio(&name, body.width, body.height, fps, lufs, save_path)
    })
    .await
    {
        Ok(Ok(summary)) => {
            st.thumb_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            st.waveform_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            st.record_active_project_recent();
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ProjectPathBody {
    path: String,
}

async fn api_project_open(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPathBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let p = PathBuf::from(body.path.trim());
    if !p.exists() {
        return (
            StatusCode::NOT_FOUND,
            format!("Projektdatei nicht gefunden: {}", p.display()),
        )
            .into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_open(p)).await {
        Ok(Ok(summary)) => {
            st.thumb_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            st.waveform_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            st.record_active_project_recent();
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_project_save(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_save_current()).await {
        Ok(Ok(val)) => {
            st.record_active_project_recent();
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn sanitize_project_save_path(raw: &str) -> Result<PathBuf, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Pfad darf nicht leer sein");
    }
    let raw_p = PathBuf::from(trimmed);
    if raw_p
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("Sicherheitsabbruch: '..'-Pfadsegmente sind beim Speichern nicht erlaubt.");
    }
    // Anchor relative paths inside the writable user data directory (`projects/`) so Program Files / macOS `/` never fail
    let mut p = if raw_p.is_relative() {
        app_paths::resolve_data_dir().join("projects").join(raw_p)
    } else {
        raw_p
    };
    let lower_win = p.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    if lower_win.starts_with("c:\\windows") || lower_win.starts_with("c:\\program files") {
        return Err("Sicherheitsabbruch: Systemverzeichnisse sind für Projektdateien gesperrt.");
    }
    if let Ok(pf) = std::env::var("ProgramFiles")
        && !pf.is_empty()
        && lower_win.starts_with(&pf.to_ascii_lowercase())
    {
        return Err("Sicherheitsabbruch: Systemverzeichnisse sind für Projektdateien gesperrt.");
    }
    let lower_unix = p.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
    for forbidden in ["/system", "/library", "/usr", "/applications", "/etc", "/bin", "/sbin"] {
        if lower_unix == forbidden || lower_unix.starts_with(&format!("{forbidden}/")) {
            return Err("Sicherheitsabbruch: Systemverzeichnisse sind für Projektdateien gesperrt.");
        }
    }
    match p.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("json") => {}
        None => {
            p.set_extension("aethercut.json");
        }
        Some(_) => {
            return Err("Sicherheitsabbruch: Projektdateien müssen auf .json enden.");
        }
    }
    Ok(p)
}

async fn api_project_save_as(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPathBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let p = match sanitize_project_save_path(&body.path) {
        Ok(p) => p,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_save_as(p)).await {
        Ok(Ok(val)) => {
            st.record_active_project_recent();
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct BrowseOpenBody {
    #[serde(default)]
    auto_open: bool,
}

async fn api_project_browse_open(
    State(st): State<WebState>,
    headers: HeaderMap,
    body: Option<Json<BrowseOpenBody>>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let auto_open = body.map(|b| b.auto_open).unwrap_or(false);
    let init_dir = st.engine.project_dir().or_else(|| {
        let p = app_paths::resolve_data_dir().join("projects");
        if p.is_dir() { Some(p) } else { Some(app_paths::resolve_data_dir()) }
    });

    let picked = tokio::task::spawn_blocking(move || {
        recent_projects::open_native_project_dialog(init_dir.as_deref())
    })
    .await;

    let chosen = match picked {
        Ok(Ok(Some(p))) => p,
        Ok(Ok(None)) => {
            return Json(json!({ "cancelled": true, "path": null, "opened": false })).into_response();
        }
        Ok(Err(e)) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let norm = recent_projects::normalize_path_string(&chosen);
    if !auto_open {
        return Json(json!({ "cancelled": false, "path": norm, "opened": false })).into_response();
    }

    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_open(chosen)).await {
        Ok(Ok(summary)) => {
            st.thumb_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            st.waveform_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            st.record_active_project_recent();
            Json(json!({
                "cancelled": false,
                "path": norm,
                "opened": true,
                "name": summary["name"],
                "summary": summary,
            }))
            .into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct BrowseSaveBody {
    #[serde(default)]
    default_name: Option<String>,
}

async fn api_project_browse_save(
    State(st): State<WebState>,
    headers: HeaderMap,
    body: Option<Json<BrowseSaveBody>>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let default_name = body
        .and_then(|Json(b)| b.default_name)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let snap = st.engine.project_snapshot();
            let safe: String = snap
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
                .collect();
            Some(format!("{safe}.aethercut.json"))
        });
    let init_dir = st.engine.project_dir().or_else(|| {
        let p = app_paths::resolve_data_dir().join("projects");
        let _ = std::fs::create_dir_all(&p);
        Some(p)
    });

    match tokio::task::spawn_blocking(move || {
        recent_projects::save_native_project_dialog(init_dir.as_deref(), default_name.as_deref())
    })
    .await
    {
        Ok(Ok(Some(p))) => {
            Json(json!({ "cancelled": false, "path": recent_projects::normalize_path_string(&p) }))
                .into_response()
        }
        Ok(Ok(None)) => Json(json!({ "cancelled": true, "path": null })).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct ProjectDuplicateBody {
    #[serde(default)]
    name: Option<String>,
}

async fn api_project_duplicate(
    State(st): State<WebState>,
    headers: HeaderMap,
    body: Option<Json<ProjectDuplicateBody>>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let name = body.and_then(|Json(b)| b.name);
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_duplicate(name.as_deref())).await {
        Ok(Ok(val)) => {
            if let Some(p_str) = val["path"].as_str() {
                let p = PathBuf::from(p_str);
                if let Ok(doc) = aethercut_ir::load_project(&p) {
                    let mut guard = st.recent_projects.lock().unwrap_or_else(|e| e.into_inner());
                    recent_projects::record_project(&st.recent_projects_path, &mut guard, &doc, &p);
                }
            }
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ProjectRenameBody {
    name: String,
}

async fn api_project_rename(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectRenameBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_rename(&body.name)).await {
        Ok(Ok(summary)) => {
            st.record_active_project_recent();
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ProjectPinBody {
    path: String,
    pinned: bool,
}

async fn api_project_pin(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPinBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_bg = st.clone();
    let pinned = body.pinned;
    let path = body.path;
    match tokio::task::spawn_blocking(move || {
        let mut guard = st_bg
            .recent_projects
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        recent_projects::set_pinned(&st_bg.recent_projects_path, &mut guard, &path, pinned)
    })
    .await
    {
        Ok(ok) => Json(json!({ "ok": ok, "pinned": pinned })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_project_remove_recent(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPathBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_bg = st.clone();
    let path = body.path;
    match tokio::task::spawn_blocking(move || {
        let mut guard = st_bg
            .recent_projects
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        recent_projects::remove_recent(&st_bg.recent_projects_path, &mut guard, &path)
    })
    .await
    {
        Ok(removed) => Json(json!({ "removed": removed })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_project_delete_file(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPathBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let st_bg = st.clone();
    let raw = body.path;
    match tokio::task::spawn_blocking(move || -> Result<String, (StatusCode, String)> {
        let target = PathBuf::from(raw.trim());
        let target_norm = recent_projects::normalize_path_string(&target);
        if let Some(cur) = st_bg.engine.project_path()
            && recent_projects::normalize_path_string(&cur).eq_ignore_ascii_case(&target_norm)
        {
            return Err((
                StatusCode::BAD_REQUEST,
                "Das aktuell geöffnete Projekt kann nicht gelöscht werden.".into(),
            ));
        }
        if target.exists() {
            // Safety: only delete verified AetherCut project .json files (schema_version + tracks + canvas + assets)
            if recent_projects::inspect_project_file(&target, false, 0).is_none() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "Sicherheitsabbruch: Datei ist keine gültige AetherCut-Projektdatei.".into(),
                ));
            }
            if let Err(e) = std::fs::remove_file(&target) {
                return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()));
            }
        }
        let mut guard = st_bg
            .recent_projects
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        recent_projects::remove_recent(&st_bg.recent_projects_path, &mut guard, &target_norm);
        Ok(target_norm)
    })
    .await
    {
        Ok(Ok(target_norm)) => Json(json!({ "deleted": true, "path": target_norm })).into_response(),
        Ok(Err((code, msg))) => (code, msg).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_project_reveal(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ProjectPathBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let p = PathBuf::from(body.path.trim());
    match tokio::task::spawn_blocking(move || recent_projects::reveal_in_explorer(&p)).await {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct FsListQuery {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    filter: Option<String>,
}

async fn api_fs_list(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<FsListQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let active_dir = st.engine.project_dir();
    let req_path = q.path;
    let filter_mode = q.filter.unwrap_or_else(|| "projects".to_string());
    match tokio::task::spawn_blocking(move || {
        recent_projects::list_filesystem_dir(req_path.as_deref(), active_dir.as_deref(), &filter_mode)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct FsMkdirBody {
    parent: String,
    name: String,
}

async fn api_fs_mkdir(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<FsMkdirBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match tokio::task::spawn_blocking(move || {
        recent_projects::create_directory(&body.parent, &body.name)
    })
    .await
    {
        Ok(Ok(path)) => Json(json!({ "ok": true, "path": path })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_project_archive(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.project_create_backup_archive()).await {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct TransitionInput {
    kind: String,
    #[serde(default)]
    duration_ms: i64,
}

#[derive(Deserialize)]
struct ClipAudioInput {
    bus: String,
    gain_db: f32,
    muted: bool,
    fade_in_ms: i64,
    fade_out_ms: i64,
}

#[derive(Deserialize)]
struct ClipPropertiesBody {
    clip_id: String,
    #[serde(default)]
    blend_mode: Option<String>,
    #[serde(default)]
    transition_in: Option<TransitionInput>,
    #[serde(default)]
    transition_out: Option<TransitionInput>,
    #[serde(default)]
    audio: Option<ClipAudioInput>,
}

fn parse_transition_input(
    tr: TransitionInput,
    existing: Option<&TransitionSpec>,
) -> Option<TransitionSpec> {
    let kind_l = tr.kind.trim().to_ascii_lowercase();
    if kind_l == "none" || tr.duration_ms <= 0 {
        return None;
    }
    let existing_kind = existing.map(|e| &e.kind);
    let k = match kind_l.as_str() {
        "dip_to_color" | "dip_to_black" => match existing_kind {
            Some(TransitionKind::DipToColor { rgba }) => TransitionKind::DipToColor { rgba: *rgba },
            _ => TransitionKind::DipToColor {
                rgba: [0.0, 0.0, 0.0, 1.0],
            },
        },
        "wipe" => match existing_kind {
            Some(TransitionKind::Wipe { angle_deg }) => TransitionKind::Wipe {
                angle_deg: *angle_deg,
            },
            _ => TransitionKind::Wipe { angle_deg: 0.0 },
        },
        "slide" => match existing_kind {
            Some(TransitionKind::Slide { direction }) => TransitionKind::Slide {
                direction: direction.clone(),
            },
            _ => TransitionKind::Slide {
                direction: "left".into(),
            },
        },
        "zoom" | "zoom_blur" => match existing_kind {
            Some(TransitionKind::Zoom {
                scale_factor,
                blur_strength,
            }) => TransitionKind::Zoom {
                scale_factor: *scale_factor,
                blur_strength: *blur_strength,
            },
            _ => TransitionKind::Zoom {
                scale_factor: 1.85,
                blur_strength: 0.45,
            },
        },
        "whip_pan" | "whippan" => match existing_kind {
            Some(TransitionKind::WhipPan {
                direction,
                blur_strength,
            }) => TransitionKind::WhipPan {
                direction: direction.clone(),
                blur_strength: *blur_strength,
            },
            _ => TransitionKind::WhipPan {
                direction: "left".into(),
                blur_strength: 0.65,
            },
        },
        "luma_matte" | "lumamatte" => match existing_kind {
            Some(TransitionKind::LumaMatte { softness, invert }) => TransitionKind::LumaMatte {
                softness: *softness,
                invert: *invert,
            },
            _ => TransitionKind::LumaMatte {
                softness: 0.18,
                invert: false,
            },
        },
        _ => TransitionKind::CrossDissolve,
    };
    Some(TransitionSpec {
        kind: k,
        duration_ticks: tr.duration_ms.clamp(50, 10_000) * TICKS_PER_MS,
    })
}

fn parse_audio_bus(s: &str) -> AudioBusId {
    match s.to_lowercase().as_str() {
        "screencast" => AudioBusId::Screencast,
        "music" => AudioBusId::Music,
        "sfx" => AudioBusId::Sfx,
        "ambience" => AudioBusId::Ambience,
        _ => AudioBusId::Voice,
    }
}

async fn api_clip_properties(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ClipPropertiesBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bm = body.blend_mode.as_deref().map(|m| match m.to_lowercase().as_str() {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "add" => BlendMode::Add,
        "soft_light" => BlendMode::SoftLight,
        _ => BlendMode::Normal,
    });
    let doc_snap = st.engine.project_snapshot();
    let existing_clip = doc_snap
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == body.clip_id);
    let tr_in = body
        .transition_in
        .map(|tr| parse_transition_input(tr, existing_clip.and_then(|c| c.transition_in.as_ref())));
    let tr_out = body
        .transition_out
        .map(|tr| parse_transition_input(tr, existing_clip.and_then(|c| c.transition_out.as_ref())));

    let audio_spec = if let Some(a) = body.audio {
        let existing = existing_clip
            .map(|c| c.audio.clone())
            .unwrap_or_else(ClipAudioSpec::default);
        let mut next = existing;
        next.bus = parse_audio_bus(&a.bus);
        next.gain_db = Animatable::Static(a.gain_db.clamp(-60.0, 24.0));
        next.muted = a.muted;
        next.fade_in_ticks = a.fade_in_ms.clamp(0, 10_000) * TICKS_PER_MS;
        next.fade_out_ticks = a.fade_out_ms.clamp(0, 10_000) * TICKS_PER_MS;
        Some(next)
    } else {
        None
    };

    let audio_changed = audio_spec.is_some();
    let eng = st.engine.clone();
    let cid = body.clip_id;
    match tokio::task::spawn_blocking(move || {
        eng.clip_set_properties(&cid, bm, tr_in, tr_out, audio_spec)
    })
    .await
    {
        Ok(Ok(summary)) => {
            if audio_changed {
                *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_audio_mixer(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.audio_measure_timeline_ebu_r128()).await {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioBusBody {
    bus: String,
    gain_db: f32,
    muted: bool,
}

async fn api_audio_bus(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioBusBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bus_id = parse_audio_bus(&body.bus);
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.audio_set_bus(bus_id, body.gain_db, body.muted))
        .await
    {
        Ok(Ok(summary)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioMasterBody {
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    target_lufs: Option<f32>,
    #[serde(default)]
    reference_clip_id: Option<String>,
}

async fn api_audio_master(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioMasterBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let target = if body.profile.is_some() {
        body.target_lufs
    } else {
        Some(body.target_lufs.unwrap_or_else(|| {
            st.admin_config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .broadcast
                .target_lufs
        }))
    };
    let eng = st.engine.clone();
    let profile = body.profile;
    let ref_clip = body.reference_clip_id;
    match tokio::task::spawn_blocking(move || {
        eng.audio_ai_auto_master(profile.as_deref(), target, ref_clip.as_deref())
    })
    .await
    {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioMasterAnalyzeQuery {
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    target_lufs: Option<f32>,
    #[serde(default)]
    reference_clip_id: Option<String>,
}

async fn api_audio_master_analyze(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<AudioMasterAnalyzeQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.audio_master_analyze(
            q.profile.as_deref(),
            q.target_lufs,
            q.reference_clip_id.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_audio_master_auto(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioMasterBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.audio_ai_auto_master(
            body.profile.as_deref(),
            body.target_lufs,
            body.reference_clip_id.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioMasterConfigBody {
    master_audio: aethercut_ir::MasterBusDsp,
}

async fn api_audio_master_config(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioMasterConfigBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.audio_set_master_dsp(body.master_audio)).await {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ClipKeyframesBody {
    clip_id: String,
    channel: String,
    #[serde(default)]
    keyframes: Vec<Keyframe<f32>>,
    #[serde(default)]
    static_value: Option<f32>,
}

async fn api_clip_keyframes(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ClipKeyframesBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let is_audio_ch = body.channel == "gain_db";
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.clip_set_keyframes(&body.clip_id, &body.channel, body.keyframes, body.static_value)
    })
    .await
    {
        Ok(Ok(summary)) => {
            if is_audio_ch {
                *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ClipAudioEditorBody {
    clip_id: String,
    #[serde(default)]
    bus: Option<String>,
    #[serde(default)]
    muted: Option<bool>,
    #[serde(default)]
    pan: Option<f32>,
    #[serde(default)]
    static_gain_db: Option<f32>,
    #[serde(default)]
    fade_in_ms: Option<i64>,
    #[serde(default)]
    fade_out_ms: Option<i64>,
    #[serde(default)]
    j_cut_ms: Option<i64>,
    #[serde(default)]
    l_cut_ms: Option<i64>,
    #[serde(default)]
    dsp: Option<ClipAudioDsp>,
}

async fn api_clip_audio_editor(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ClipAudioEditorBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bus = body.bus.as_deref().map(parse_audio_bus);
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.clip_set_audio_editor(
            &body.clip_id,
            bus,
            body.muted,
            body.pan,
            body.static_gain_db,
            body.fade_in_ms,
            body.fade_out_ms,
            body.j_cut_ms,
            body.l_cut_ms,
            body.dsp,
        )
    })
    .await
    {
        Ok(Ok(summary)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioBusDuckBody {
    bus: String,
    enabled: bool,
    #[serde(default = "default_duck_src")]
    source_bus: String,
    #[serde(default = "default_duck_depth")]
    depth_db: f32,
    #[serde(default = "default_duck_lookahead")]
    lookahead_ms: u32,
}
fn default_duck_src() -> String {
    "voice".into()
}
fn default_duck_depth() -> f32 {
    -14.0
}
fn default_duck_lookahead() -> u32 {
    120
}

async fn api_audio_bus_ducking(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioBusDuckBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bus_id = parse_audio_bus(&body.bus);
    let cfg = SidechainDuckConfig {
        enabled: body.enabled,
        source_bus: parse_audio_bus(&body.source_bus),
        depth_db: body.depth_db.clamp(-36.0, 0.0),
        lookahead_ms: body.lookahead_ms.clamp(0, 500),
        attack_ms: 40,
        release_ms: 250,
    };
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || eng.audio_set_bus_ducking(bus_id, Some(cfg))).await {
        Ok(Ok(summary)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(summary).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioClipAnalyzeQuery {
    clip_id: String,
    #[serde(default = "default_analyze_bins")]
    bins: usize,
    #[serde(default = "default_silence_thresh")]
    threshold_db: f32,
    #[serde(default = "default_silence_min_ms")]
    min_ms: u32,
}
fn default_analyze_bins() -> usize {
    240
}
fn default_silence_thresh() -> f32 {
    -38.0
}
fn default_silence_min_ms() -> u32 {
    350
}

async fn api_audio_clip_analyze(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<AudioClipAnalyzeQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.clip_audio_analyze(&q.clip_id, q.bins, q.threshold_db, q.min_ms)
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioClipNormalizeBody {
    clip_id: String,
    #[serde(default = "default_norm_mode")]
    mode: String,
    #[serde(default = "default_norm_target")]
    target_db: f32,
}
fn default_norm_mode() -> String {
    "lufs".into()
}
fn default_norm_target() -> f32 {
    -16.0
}

async fn api_audio_clip_normalize(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioClipNormalizeBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.clip_audio_normalize(&body.clip_id, &body.mode, body.target_db)
    })
    .await
    {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct AudioClipSilenceBody {
    clip_id: String,
    #[serde(default = "default_silence_thresh")]
    threshold_db: f32,
    #[serde(default = "default_silence_min_ms")]
    min_ms: u32,
    #[serde(default = "default_silence_pad_ms")]
    pad_ms: u32,
}
fn default_silence_pad_ms() -> u32 {
    60
}

async fn api_audio_clip_remove_silences(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AudioClipSilenceBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.clip_audio_remove_silences(&body.clip_id, body.threshold_db, body.min_ms, body.pad_ms)
    })
    .await
    {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_ai_status(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Json(ai_director::director_status(&cfg)).into_response()
}

#[derive(Deserialize)]
struct AiChatBody {
    prompt: String,
    #[serde(default)]
    playhead_tick: Tick,
    #[serde(default)]
    selected_clip_id: Option<String>,
}

async fn api_ai_chat(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AiChatBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let eng = st.engine.clone();
    let prompt = body.prompt;
    let tick = body.playhead_tick;
    let sel = body.selected_clip_id;
    match tokio::task::spawn_blocking(move || {
        ai_director::handle_director_chat(&eng, &cfg, &prompt, tick, sel.as_deref())
    })
    .await
    {
        Ok(resp) => {
            if resp.project_changed {
                *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Json(resp).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

// ============================================================================
// 1-CLICK LOCAL MODEL DOWNLOADER & SHA-256 VERIFICATION ENDPOINTS
// ============================================================================

#[derive(Deserialize)]
struct AdminModelActionBody {
    model_id: String,
    #[serde(default)]
    expected_sha256: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    local_path: Option<String>,
}

fn find_model_profile_safe(
    cfg: &AdminConfig,
    body: &AdminModelActionBody,
    allow_unsaved_overrides: bool,
) -> Result<AiModelProfile, String> {
    let mut prof = cfg
        .models
        .iter()
        .find(|m| m.id == body.model_id)
        .cloned()
        .ok_or_else(|| "Unbekannte Modell-ID".to_string())?;

    if allow_unsaved_overrides && !prof.builtin {
        if let Some(ref u) = body.base_url
            && !u.trim().is_empty()
        {
            prof.base_url = u.trim().to_string();
        }
        if let Some(ref lp) = body.local_path
            && !lp.trim().is_empty()
        {
            prof.local_path = lp.trim().to_string();
        }
    }
    if allow_unsaved_overrides
        && let Some(ref sha) = body.expected_sha256
        && !sha.trim().is_empty()
    {
        if !prof.expected_sha256.trim().is_empty()
            && !prof
                .expected_sha256
                .trim()
                .eq_ignore_ascii_case(sha.trim())
        {
            return Err(
                "Gepinnter SHA-256-Hash darf nicht über diese Aktion überschrieben werden."
                    .into(),
            );
        }
        if prof.expected_sha256.trim().is_empty() {
            prof.expected_sha256 = sha.trim().to_string();
        }
    }
    Ok(prof)
}

async fn api_admin_model_download(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AdminModelActionBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let profile = match find_model_profile_safe(&cfg, &body, true) {
        Ok(p) => p,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    match st
        .model_downloads
        .start_download(&cfg, &profile, body.expected_sha256)
    {
        Ok(job) => Json(json!({ "job": job })).into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

async fn api_admin_model_downloads(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    Json(json!({ "jobs": st.model_downloads.list_jobs() })).into_response()
}

async fn api_admin_model_download_cancel(
    State(st): State<WebState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cancelled = st.model_downloads.cancel_job(&job_id);
    Json(json!({ "cancelled": cancelled, "job_id": job_id })).into_response()
}

async fn api_admin_model_verify(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AdminModelActionBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let profile = match find_model_profile_safe(&cfg, &body, true) {
        Ok(p) => p,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    match tokio::task::spawn_blocking(move || model_downloader::verify_installed_model(&cfg, &profile))
        .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(msg)) => (StatusCode::BAD_REQUEST, msg).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_admin_model_delete(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<AdminModelActionBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Never accept unsaved local_path overrides on delete: only delete the persisted profile file!
    let profile = match find_model_profile_safe(&cfg, &body, false) {
        Ok(p) => p,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    match model_downloader::delete_installed_model(&cfg, &profile, &st.model_downloads) {
        Ok(msg) => Json(json!({ "ok": true, "message": msg })).into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

// ============================================================================
// LIVE TRANSCRIPTION, AUTO-SUBTITLES (SRT/VTT + KARAOKE) & RETAKE/SILENCE CUT
// ============================================================================

#[derive(Deserialize)]
struct TranscriptAssetQuery {
    asset_id: String,
}

#[derive(Deserialize)]
struct TranscriptRunBody {
    asset_id: String,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Deserialize)]
struct TranscriptUpdateBody {
    transcript: Transcript,
}

#[derive(Deserialize)]
struct TranscriptDownloadQuery {
    asset_id: String,
    #[serde(default = "default_sub_fmt")]
    format: String,
    #[serde(default = "default_sub_max_words")]
    max_words: usize,
}
fn default_sub_fmt() -> String {
    "srt".into()
}
fn default_sub_max_words() -> usize {
    7
}

#[derive(Deserialize)]
struct TranscriptKaraokeBody {
    asset_id: String,
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default = "default_karaoke_hex")]
    highlight_hex: String,
    #[serde(default = "default_sub_max_words")]
    max_words: usize,
}
fn default_karaoke_hex() -> String {
    "#F59E0B".into()
}

#[derive(Deserialize)]
struct TranscriptCutRetakesBody {
    asset_id: String,
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default)]
    drop_segment_ids: Option<Vec<String>>,
    #[serde(default = "default_retake_sim")]
    similarity_threshold: f32,
    #[serde(default = "default_cut_pad_ms")]
    pad_ms: i64,
    #[serde(default = "default_true_bool")]
    micro_punch_in: bool,
}
fn default_retake_sim() -> f32 {
    0.58
}
fn default_cut_pad_ms() -> i64 {
    60
}
fn default_true_bool() -> bool {
    true
}

#[derive(Deserialize)]
struct TranscriptSilenceBody {
    asset_id: String,
    #[serde(default)]
    track_id: Option<String>,
    #[serde(default = "default_cut_pad_ms")]
    pad_ms: i64,
    #[serde(default = "default_true_bool")]
    micro_punch_in: bool,
}

fn resolve_configured_whisper_path(cfg: &AdminConfig) -> PathBuf {
    if let Some(prof) = cfg
        .models
        .iter()
        .find(|m| m.id == "whisper-large-v3-turbo-q5_0")
    {
        admin_config::resolve_model_target_path_unchecked(cfg, prof)
    } else {
        PathBuf::from(&cfg.security.models_dir).join("ggml-large-v3-turbo-q5_0.bin")
    }
}

fn whisper_runtime_status(cfg: &AdminConfig) -> serde_json::Value {
    let whisper_bin = resolve_configured_whisper_path(cfg);
    let silero_onnx = cfg
        .models
        .iter()
        .find(|m| m.id == "silero-vad-v5")
        .map(|p| admin_config::resolve_model_target_path_unchecked(cfg, p))
        .unwrap_or_else(|| PathBuf::from(&cfg.security.models_dir).join("silero_vad.onnx"));
    let whisper_compiled = cfg!(feature = "whisper");
    let whisper_file_ready = whisper_bin.is_file();
    json!({
        "whisper_compiled": whisper_compiled,
        "whisper_model_installed": whisper_file_ready,
        "silero_vad_installed": silero_onnx.is_file(),
        "active_engine": if whisper_compiled && whisper_file_ready {
            "whisper_rs_large_v3_turbo"
        } else {
            "vad_fallback"
        },
        "models_dir": cfg.security.models_dir,
        "default_language": cfg.broadcast.default_language,
        "max_subtitle_cps": cfg.broadcast.max_subtitle_cps,
    })
}

async fn api_transcript_get(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<TranscriptAssetQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let rt = whisper_runtime_status(&cfg);
    match st.engine.media_get_transcript(&q.asset_id) {
        Ok(Some(tr)) => {
            let retakes = detect_retakes(&tr, 0.58);
            let cues = AetherEngine::build_subtitle_cues_from_transcript(&tr, 7);
            Json(json!({
                "transcript": tr,
                "retakes": retakes,
                "cue_count": cues.len(),
                "runtime": rt,
            }))
            .into_response()
        }
        Ok(None) => Json(json!({
            "transcript": null,
            "retakes": [],
            "cue_count": 0,
            "runtime": rt,
        }))
        .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_transcript_run(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TranscriptRunBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let cfg = st.admin_config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let lang = body
        .language
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.broadcast.default_language.clone());
    let whisper_path = resolve_configured_whisper_path(&cfg);
    let rt = whisper_runtime_status(&cfg);
    let eng = st.engine.clone();
    let asset_id = body.asset_id;
    match tokio::task::spawn_blocking(move || {
        eng.media_transcribe_with_models_dir(&asset_id, &lang, Some(&whisper_path))
    })
    .await
    {
        Ok(Ok(tr)) => {
            let retakes = detect_retakes(&tr, 0.58);
            let cues = AetherEngine::build_subtitle_cues_from_transcript(&tr, 7);
            Json(json!({
                "transcript": tr,
                "retakes": retakes,
                "cue_count": cues.len(),
                "runtime": rt,
            }))
            .into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_transcript_update(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TranscriptUpdateBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    if let Err(e) = st.engine.media_save_transcript(&body.transcript) {
        return (StatusCode::BAD_REQUEST, e.to_string()).into_response();
    }
    let tr = st
        .engine
        .media_get_transcript(&body.transcript.asset_id)
        .ok()
        .flatten()
        .unwrap_or(body.transcript);
    let retakes = detect_retakes(&tr, 0.58);
    let cues = AetherEngine::build_subtitle_cues_from_transcript(&tr, 7);
    Json(json!({
        "ok": true,
        "transcript": tr,
        "retakes": retakes,
        "cue_count": cues.len(),
    }))
    .into_response()
}

async fn api_transcript_download(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<TranscriptDownloadQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let fmt = q.format.to_ascii_lowercase();
    match st
        .engine
        .export_transcript_subtitles_text(&q.asset_id, &fmt, q.max_words)
    {
        Ok((text, _count)) => {
            let (ext, mime) = if fmt == "vtt" || fmt == "webvtt" {
                ("vtt", "text/vtt; charset=utf-8")
            } else {
                ("srt", "application/x-subrip; charset=utf-8")
            };
            let safe_stem: String = q
                .asset_id
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .collect();
            let final_stem = if safe_stem.is_empty() {
                "subtitles"
            } else {
                safe_stem.as_str()
            };
            let disp = format!("attachment; filename=\"{final_stem}.{ext}\"");
            (
                [
                    (header::CONTENT_TYPE, mime.to_string()),
                    (header::CONTENT_DISPOSITION, disp),
                ],
                text,
            )
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_transcript_karaoke(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TranscriptKaraokeBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.timeline_apply_karaoke_subtitles(
            &body.asset_id,
            body.track_id.as_deref(),
            &body.highlight_hex,
            body.max_words,
        )
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_transcript_cut_retakes(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TranscriptCutRetakesBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.timeline_auto_cut_retakes(
            body.track_id.as_deref(),
            &body.asset_id,
            body.drop_segment_ids.as_deref(),
            body.similarity_threshold.clamp(0.2, 0.99),
            body.pad_ms.clamp(0, 500),
            body.micro_punch_in,
        )
    })
    .await
    {
        Ok(Ok(res)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(res).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_transcript_remove_silences(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TranscriptSilenceBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let doc = st.engine.project_snapshot();
    let track_id = body
        .track_id
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            doc.tracks
                .iter()
                .find(|t| t.clips.iter().any(|c| c.asset_id == body.asset_id))
                .map(|t| t.id.clone())
        })
        .or_else(|| doc.tracks.first().map(|t| t.id.clone()))
        .unwrap_or_else(|| "v1".to_string());
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.timeline_remove_silences(
            &track_id,
            &body.asset_id,
            body.pad_ms.clamp(0, 500),
            body.micro_punch_in,
        )
    })
    .await
    {
        Ok(Ok(res)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(res).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

// ============================================================================
// DELIVER SIDECAR EXPORTS (SRT / WEBVTT / YOUTUBE & LMS CHAPTERS) + MULTI-CAM SYNC
// ============================================================================

#[derive(Deserialize)]
struct ExportChaptersQuery {
    #[serde(default = "default_chap_fmt")]
    format: String,
}
fn default_chap_fmt() -> String {
    "txt".into()
}

#[derive(Deserialize)]
struct ExportSidecarsBody {
    #[serde(default)]
    stem: Option<String>,
    #[serde(default)]
    asset_id: Option<String>,
    #[serde(default = "default_sub_max_words")]
    max_words: usize,
}

#[derive(Deserialize)]
struct SyncAnalyzeBody {
    ref_asset_id: String,
    target_asset_id: String,
}

#[derive(Deserialize)]
struct SyncApplyBody {
    ref_asset_id: String,
    target_asset_id: String,
    start_offset_ticks: Tick,
    #[serde(default)]
    drift_ppm: Option<f64>,
    #[serde(default)]
    target_clip_id: Option<String>,
}

fn is_windows_reserved_device_name(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    matches!(
        up.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn safe_export_stem(raw: &str, fallback: &str) -> String {
    let trimmed_raw = raw.trim();
    let stripped = if trimmed_raw.len() >= 4
        && trimmed_raw[trimmed_raw.len() - 4..].eq_ignore_ascii_case(".mp4")
    {
        &trimmed_raw[..trimmed_raw.len() - 4]
    } else {
        trimmed_raw
    };
    let cleaned: String = stripped
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() || is_windows_reserved_device_name(trimmed) {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

async fn api_export_chapters(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<ExportChaptersQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let fmt = q.format.to_ascii_lowercase();
    let doc = st.engine.project_snapshot();
    let stem = safe_export_stem(&doc.name, "aethercut_chapters");
    match st.engine.export_chapters_text(&fmt) {
        Ok((text, _count)) => {
            let (ext, mime) = if fmt == "json" {
                ("chapters.json", "application/json; charset=utf-8")
            } else {
                ("chapters.txt", "text/plain; charset=utf-8")
            };
            let disp = format!("attachment; filename=\"{stem}.{ext}\"");
            (
                [
                    (header::CONTENT_TYPE, mime.to_string()),
                    (header::CONTENT_DISPOSITION, disp),
                ],
                text,
            )
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_export_sidecars(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ExportSidecarsBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let doc = eng.project_snapshot();
        let stem = safe_export_stem(
            body.stem.as_deref().unwrap_or(&doc.name),
            "aethercut_export",
        );
        let out_dir = eng
            .project_dir()
            .unwrap_or_else(app_paths::resolve_data_dir)
            .join("exports");

        let mut cues = Vec::new();
        let candidate_ids: Vec<String> = if let Some(ref aid) = body.asset_id
            && !aid.trim().is_empty()
        {
            vec![aid.trim().to_string()]
        } else {
            doc.assets.keys().cloned().collect()
        };
        let mut resolved_asset_id: Option<String> = None;
        for aid in candidate_ids {
            if let Ok(Some(tr)) = eng.media_get_transcript(&aid)
                && !tr.segments.is_empty()
            {
                cues = AetherEngine::build_subtitle_cues_from_transcript(&tr, body.max_words);
                resolved_asset_id = Some(aid);
                break;
            }
        }

        if cues.is_empty() {
            // Do NOT overwrite existing SRT/VTT files with empty content — write only chapters!
            std::fs::create_dir_all(&out_dir)?;
            let (chap_txt, chap_cnt) = eng.export_chapters_text("txt")?;
            let (chap_json, _) = eng.export_chapters_text("json")?;
            let chap_txt_path = out_dir.join(format!("{stem}.chapters.txt"));
            let chap_json_path = out_dir.join(format!("{stem}.chapters.json"));
            std::fs::write(&chap_txt_path, &chap_txt)?;
            std::fs::write(&chap_json_path, &chap_json)?;
            return Ok(json!({
                "srt_path": null,
                "vtt_path": null,
                "chapters_txt_path": chap_txt_path.to_string_lossy(),
                "chapters_json_path": chap_json_path.to_string_lossy(),
                "cue_count": 0,
                "chapter_count": chap_cnt,
                "transcript_asset_id": null,
            }));
        }

        let mut val = eng.export_subtitles_and_chapters(&cues, &out_dir, &stem)?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "transcript_asset_id".into(),
                resolved_asset_id
                    .map(serde_json::Value::String)
                    .unwrap_or(serde_json::Value::Null),
            );
        }
        Ok(val)
    })
    .await
    {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_sync_analyze(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<SyncAnalyzeBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    if body.ref_asset_id.trim().is_empty() || body.target_asset_id.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "Referenz- und Ziel-Asset müssen gewählt werden.")
            .into_response();
    }
    if body.ref_asset_id == body.target_asset_id {
        return (StatusCode::BAD_REQUEST, "Referenz- und Ziel-Asset müssen unterschiedlich sein.")
            .into_response();
    }
    let eng = st.engine.clone();
    let ref_id = body.ref_asset_id;
    let tgt_id = body.target_asset_id;
    match tokio::task::spawn_blocking(move || eng.media_sync_streams(&ref_id, &tgt_id)).await {
        Ok(Ok(res)) => Json(json!({
            "start_offset_sec": res.start_offset_sec,
            "start_offset_ms": (res.start_offset_sec * 1000.0 * 10.0).round() / 10.0,
            "start_offset_ticks": res.start_offset_tick,
            "drift_ppm": (res.drift_ppm * 10.0).round() / 10.0,
            "confidence": (res.confidence * 10.0).round() / 10.0,
            "window_matches": res.inlier_count,
            "total_windows": res.total_windows,
            "low_confidence": res.low_confidence_warning,
        }))
        .into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_sync_apply(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<SyncApplyBody>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    match tokio::task::spawn_blocking(move || {
        eng.timeline_apply_sync_offset(
            &body.ref_asset_id,
            &body.target_asset_id,
            body.start_offset_ticks,
            body.drift_ppm,
            body.target_clip_id.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(val)) => {
            *st.audio_mix_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Json(val).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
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

    #[test]
    fn track_add_remove_and_wav_mix_work_end_to_end() {
        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let added_v = engine.track_add(TrackKind::Video, None).unwrap();
        let added_a = engine
            .track_add(TrackKind::Audio, Some("Voiceover".into()))
            .unwrap();
        let vid = added_v["track_id"].as_str().unwrap().to_string();
        let aid = added_a["track_id"].as_str().unwrap().to_string();
        assert_eq!(engine.project_snapshot().tracks.len(), 2);

        let (rev, _rep, wav) = engine.render_timeline_audio_wav().unwrap();
        assert!(rev >= 2);
        assert!(wav.len() >= 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");

        engine.track_remove(&aid).unwrap();
        engine.track_remove(&vid).unwrap();
        assert_eq!(engine.project_snapshot().tracks.len(), 0);
    }

    #[test]
    fn fx_dag_preserves_chroma_and_color_grade_nodes_and_toggles() {
        use aethercut_ir::{AssetKind, AssetRecord, IrOp, IrTransaction, TICKS_PER_SEC};

        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let added_v = engine.track_add(TrackKind::Video, None).unwrap();
        let vid = added_v["track_id"].as_str().unwrap().to_string();
        let rev = engine.project_snapshot().revision_id;
        engine
            .project_apply_patch(
                IrTransaction {
                    base_revision_id: rev,
                    reason: "add dummy asset".into(),
                    ops: vec![IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a1".into(),
                            path: "dummy.mp4".into(),
                            sha256: "abc".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 3 * TICKS_PER_SEC,
                            width: Some(1920),
                            height: Some(1080),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: None,
                            audio_channels: None,
                        },
                    }],
                },
                false,
            )
            .unwrap();
        engine.timeline_place_asset(&vid, "a1", 0, None).unwrap();
        let clip_id = engine.project_snapshot().tracks[0].clips[0].id.clone();

        engine
            .fx_set_chroma_key(&clip_id, &ChromaKeyParams::default())
            .unwrap();
        let grade = ColorGradeParams {
            exposure_ev: 0.5,
            ..Default::default()
        };
        engine.fx_set_color_grade(&clip_id, &grade).unwrap();

        let snap = engine.project_snapshot();
        let dag = &snap.tracks[0].clips[0].fx_graph;
        assert_eq!(dag.nodes.len(), 2);
        assert_eq!(dag.topological_order().unwrap(), vec!["chroma_key", "color_grade"]);

        engine.fx_toggle_node(&clip_id, "color_grade", false).unwrap();
        assert!(!engine.project_snapshot().tracks[0].clips[0].fx_graph.nodes[1].enabled);

        engine.fx_remove_node(&clip_id, "chroma_key").unwrap();
        let dag2 = &engine.project_snapshot().tracks[0].clips[0].fx_graph;
        assert_eq!(dag2.nodes.len(), 1);
        assert_eq!(dag2.topological_order().unwrap(), vec!["color_grade"]);
    }

    #[test]
    fn studio_v4_project_manager_fairlight_and_clip_properties_work() {
        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let tmp_proj = std::env::temp_dir().join(format!(
            "aethercut_v4_proj_{}.json",
            Uuid::new_v4().simple()
        ));
        engine
            .project_create_studio(
                "Studio v4 Test",
                1280,
                720,
                FrameRate::FPS_24,
                -16.0,
                Some(tmp_proj.clone()),
            )
            .unwrap();
        assert_eq!(engine.project_snapshot().tracks.len(), 2);
        assert!(tmp_proj.exists());

        // Fairlight bus mutation + EBU R128 measurement
        engine.audio_set_bus(AudioBusId::Music, -7.5, false).unwrap();
        let mixer = engine.audio_measure_timeline_ebu_r128().unwrap();
        assert_eq!(mixer["target_lufs"].as_f64().unwrap(), -16.0);
        assert!((mixer["audio_buses"]["music"]["gain_db"].as_f64().unwrap() - (-7.5)).abs() < 0.05);

        // Save As & Re-Open
        let tmp_copy = std::env::temp_dir().join(format!(
            "aethercut_v4_copy_{}.json",
            Uuid::new_v4().simple()
        ));
        engine.project_save_as(tmp_copy.clone()).unwrap();
        assert!(tmp_copy.exists());
        engine.project_open(tmp_copy.clone()).unwrap();
        assert_eq!(engine.project_snapshot().name, "Studio v4 Test");

        let _ = std::fs::remove_file(&tmp_proj);
        let _ = std::fs::remove_file(&tmp_copy);
    }

    #[test]
    fn studio_v5_keyframes_and_audio_editor_roundtrip() {
        use aethercut_ir::{AssetKind, AssetRecord, Interpolation, IrOp, IrTransaction, TICKS_PER_SEC};

        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let added_v = engine.track_add(TrackKind::Video, Some("V1".into())).unwrap();
        let vid = added_v["track_id"].as_str().unwrap().to_string();
        let rev = engine.project_snapshot().revision_id;
        engine
            .project_apply_patch(
                IrTransaction {
                    base_revision_id: rev,
                    reason: "add asset for v5 test".into(),
                    ops: vec![IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a_v5".into(),
                            path: "dummy.mp4".into(),
                            sha256: "v5".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 4 * TICKS_PER_SEC,
                            width: Some(1920),
                            height: Some(1080),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(48_000),
                            audio_channels: Some(2),
                        },
                    }],
                },
                false,
            )
            .unwrap();
        engine.timeline_place_asset(&vid, "a_v5", 0, None).unwrap();
        let clip_id = engine.project_snapshot().tracks[0].clips[0].id.clone();

        // 1. Set Bezier keyframes on pos_x and Spring keyframes on scale_x
        engine
            .clip_set_keyframes(
                &clip_id,
                "pos_x",
                vec![
                    Keyframe {
                        tick: 0,
                        value: -200.0,
                        interpolation: Interpolation::CubicBezier {
                            x1: 0.42,
                            y1: 0.0,
                            x2: 0.58,
                            y2: 1.0,
                        },
                    },
                    Keyframe {
                        tick: 2 * TICKS_PER_SEC,
                        value: 100.0,
                        interpolation: Interpolation::Linear,
                    },
                ],
                None,
            )
            .unwrap();
        engine
            .clip_set_keyframes(
                &clip_id,
                "scale_x",
                vec![
                    Keyframe {
                        tick: 0,
                        value: 1.0,
                        interpolation: Interpolation::Spring {
                            mass: 1.0,
                            stiffness: 180.0,
                            damping: 12.0,
                        },
                    },
                    Keyframe {
                        tick: 2 * TICKS_PER_SEC,
                        value: 1.35,
                        interpolation: Interpolation::Linear,
                    },
                ],
                None,
            )
            .unwrap();
        // Also keyframe audio gain_db
        engine
            .clip_set_keyframes(
                &clip_id,
                "gain_db",
                vec![
                    Keyframe {
                        tick: 0,
                        value: 0.0,
                        interpolation: Interpolation::Linear,
                    },
                    Keyframe {
                        tick: TICKS_PER_SEC,
                        value: -12.0,
                        interpolation: Interpolation::Linear,
                    },
                ],
                None,
            )
            .unwrap();

        let snap = engine.project_snapshot();
        let c = &snap.tracks[0].clips[0];
        assert!((c.transform.position.evaluate(0)[0] - (-200.0)).abs() < 1e-3);
        assert!((c.transform.position.evaluate(TICKS_PER_SEC)[0] - (-50.0)).abs() < 1.0);
        assert!(c.transform.scale.evaluate(TICKS_PER_SEC / 4)[0] > 1.35);
        assert!((c.audio.gain_db.evaluate(TICKS_PER_SEC / 2) - (-6.0)).abs() < 0.1);

        // 2. Update audio editor DSP + Pan + Bus Ducking without destroying gain_db keyframes
        engine
            .clip_set_audio_editor(
                &clip_id,
                Some(AudioBusId::Voice),
                Some(false),
                Some(-0.35),
                None,
                Some(120),
                Some(250),
                None,
                Some(300),
                Some(ClipAudioDsp {
                    hpf_hz: 90.0,
                    eq_low_db: -2.0,
                    eq_mid_hz: 2400.0,
                    eq_mid_db: 3.0,
                    eq_high_db: 1.5,
                    comp_enabled: true,
                    comp_threshold_db: -18.0,
                    comp_ratio: 3.5,
                    denoise_enabled: true,
                    noise_gate_db: -42.0,
                    deesser_strength: 0.4,
                }),
            )
            .unwrap();
        engine
            .audio_set_bus_ducking(
                AudioBusId::Music,
                Some(SidechainDuckConfig {
                    enabled: true,
                    source_bus: AudioBusId::Voice,
                    depth_db: -15.0,
                    lookahead_ms: 120,
                    attack_ms: 40,
                    release_ms: 250,
                }),
            )
            .unwrap();

        let snap2 = engine.project_snapshot();
        let c2 = &snap2.tracks[0].clips[0];
        assert!((c2.audio.pan - (-0.35)).abs() < 1e-4);
        assert_eq!(c2.audio.dsp.hpf_hz, 90.0);
        assert!(c2.audio.dsp.comp_enabled);
        // Gain keyframes still intact!
        assert!((c2.audio.gain_db.evaluate(TICKS_PER_SEC / 2) - (-6.0)).abs() < 0.1);
        assert_eq!(
            snap2.audio_buses[&AudioBusId::Music]
                .sidechain_duck
                .as_ref()
                .unwrap()
                .depth_db,
            -15.0
        );
    }

    #[test]
    fn transcript_srt_vtt_karaoke_and_auto_retake_cut_work_end_to_end() {
        use aethercut_inference::{TranscriptSegment, TranscriptWord};
        use aethercut_ir::{AssetKind, AssetRecord, IrOp, IrTransaction, TICKS_PER_SEC};

        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let added_v = engine.track_add(TrackKind::Video, Some("Cam".into())).unwrap();
        let vid = added_v["track_id"].as_str().unwrap().to_string();
        let rev = engine.project_snapshot().revision_id;
        engine
            .project_apply_patch(
                IrTransaction {
                    base_revision_id: rev,
                    reason: "add speech asset".into(),
                    ops: vec![IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a_talk".into(),
                            path: "talk.mp4".into(),
                            sha256: "talkhash".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 8 * TICKS_PER_SEC,
                            width: Some(640),
                            height: Some(360),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(48_000),
                            audio_channels: Some(2),
                        },
                    }],
                },
                false,
            )
            .unwrap();

        let tr = Transcript {
            asset_id: "a_talk".into(),
            language: "de".into(),
            provider: "test_whisper".into(),
            segments: vec![
                TranscriptSegment {
                    id: "s0".into(),
                    start_tick: 0,
                    end_tick: 1500 * TICKS_PER_MS,
                    text: "Ähm willkommen bei AetherCut Studio".into(),
                    words: vec![
                        TranscriptWord {
                            id: "w0".into(),
                            text: "Ähm".into(),
                            start_tick: 0,
                            end_tick: 300 * TICKS_PER_MS,
                            confidence: 0.9,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w1".into(),
                            text: "willkommen".into(),
                            start_tick: 300 * TICKS_PER_MS,
                            end_tick: 700 * TICKS_PER_MS,
                            confidence: 0.95,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w2".into(),
                            text: "bei".into(),
                            start_tick: 700 * TICKS_PER_MS,
                            end_tick: 950 * TICKS_PER_MS,
                            confidence: 0.96,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w3".into(),
                            text: "AetherCut".into(),
                            start_tick: 950 * TICKS_PER_MS,
                            end_tick: 1250 * TICKS_PER_MS,
                            confidence: 0.97,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w4".into(),
                            text: "Studio".into(),
                            start_tick: 1250 * TICKS_PER_MS,
                            end_tick: 1500 * TICKS_PER_MS,
                            confidence: 0.98,
                            is_filler: false,
                        },
                    ],
                    speaker_id: None,
                },
                TranscriptSegment {
                    id: "s1".into(),
                    start_tick: 2000 * TICKS_PER_MS,
                    end_tick: 3400 * TICKS_PER_MS,
                    text: "Willkommen bei AetherCut Studio".into(),
                    words: vec![
                        TranscriptWord {
                            id: "w5".into(),
                            text: "Willkommen".into(),
                            start_tick: 2000 * TICKS_PER_MS,
                            end_tick: 2400 * TICKS_PER_MS,
                            confidence: 0.99,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w6".into(),
                            text: "bei".into(),
                            start_tick: 2400 * TICKS_PER_MS,
                            end_tick: 2650 * TICKS_PER_MS,
                            confidence: 0.99,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w7".into(),
                            text: "AetherCut".into(),
                            start_tick: 2650 * TICKS_PER_MS,
                            end_tick: 3050 * TICKS_PER_MS,
                            confidence: 0.99,
                            is_filler: false,
                        },
                        TranscriptWord {
                            id: "w8".into(),
                            text: "Studio".into(),
                            start_tick: 3050 * TICKS_PER_MS,
                            end_tick: 3400 * TICKS_PER_MS,
                            confidence: 0.99,
                            is_filler: false,
                        },
                    ],
                    speaker_id: None,
                },
            ],
        };
        engine.media_save_transcript(&tr).unwrap();

        // Filler word "Ähm" must be tagged automatically on save
        let loaded = engine.media_get_transcript("a_talk").unwrap().unwrap();
        assert!(loaded.segments[0].words[0].is_filler);
        assert!(!loaded.segments[0].words[1].is_filler);

        // SRT & WebVTT export directly from stored transcript
        let (srt, cue_cnt) = engine
            .export_transcript_subtitles_text("a_talk", "srt", 4)
            .unwrap();
        assert!(cue_cnt >= 2);
        assert!(srt.contains("-->"));
        assert!(srt.contains("AetherCut"));

        let (vtt, _) = engine
            .export_transcript_subtitles_text("a_talk", "vtt", 4)
            .unwrap();
        assert!(vtt.starts_with("WEBVTT"));

        // Karaoke word-level overlays placed onto dedicated subtitle track in 1 Undo step
        let kar = engine
            .timeline_apply_karaoke_subtitles("a_talk", None, "#F59E0B", 4)
            .unwrap();
        assert_eq!(kar["word_clip_count"].as_u64().unwrap(), 9);
        let snap_kar = engine.project_snapshot();
        let sub_track = snap_kar
            .tracks
            .iter()
            .find(|t| t.id == "g_subtitles")
            .expect("subtitle track created");
        assert_eq!(sub_track.clips.len(), 9);

        // Auto-Retake cut drops the worse take (s0 with filler) and keeps s1!
        let cut = engine
            .timeline_auto_cut_retakes(Some(&vid), "a_talk", None, 0.55, 50, true)
            .unwrap();
        assert_eq!(cut["dropped_count"].as_u64().unwrap(), 1);
        assert_eq!(cut["kept_segments"].as_u64().unwrap(), 1);
    }

    #[test]
    fn deliver_presets_reframe_chapters_and_multicam_sync_work() {
        use aethercut_ir::{AssetKind, AssetRecord, IrOp, IrTransaction, Marker, TICKS_PER_SEC};

        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let rev = engine.project_snapshot().revision_id;
        engine
            .project_apply_patch(
                IrTransaction {
                    base_revision_id: rev,
                    reason: "setup 16:9 project for presets & sync".into(),
                    ops: vec![
                        IrOp::UpsertAsset {
                            asset: AssetRecord {
                                id: "a_cam".into(),
                                path: "cam.mp4".into(),
                                sha256: "h_cam".into(),
                                kind: AssetKind::Video,
                                color_branch: ColorBranch::Camera,
                                duration_ticks: 10 * TICKS_PER_SEC,
                                width: Some(1920),
                                height: Some(1080),
                                fps: None,
                                is_vfr: false,
                                audio_sample_rate: Some(48_000),
                                audio_channels: Some(2),
                            },
                        },
                        IrOp::UpsertAsset {
                            asset: AssetRecord {
                                id: "a_mic".into(),
                                path: "mic.wav".into(),
                                sha256: "h_mic".into(),
                                kind: AssetKind::Audio,
                                color_branch: ColorBranch::Camera,
                                duration_ticks: 10 * TICKS_PER_SEC,
                                width: None,
                                height: None,
                                fps: None,
                                is_vfr: false,
                                audio_sample_rate: Some(48_000),
                                audio_channels: Some(2),
                            },
                        },
                        IrOp::AddTrack {
                            id: "v1".into(),
                            name: "Camera A".into(),
                            kind: TrackKind::Video,
                        },
                        IrOp::PlaceClip {
                            track_id: "v1".into(),
                            clip: Box::new(aethercut_ir::Clip {
                                id: "c_cam".into(),
                                asset_id: "a_cam".into(),
                                timeline_start: 2 * TICKS_PER_SEC,
                                duration: 8 * TICKS_PER_SEC,
                                source_in: 0,
                                speed: Default::default(),
                                transform: Default::default(),
                                blend_mode: Default::default(),
                                fx_graph: Default::default(),
                                audio: ClipAudioSpec::default(),
                                transition_in: None,
                                transition_out: None,
                                trigger_anchor: None,
                            }),
                        },
                        IrOp::AddMarker {
                            marker: Marker {
                                id: "m1".into(),
                                tick: 0,
                                label: "Intro".into(),
                                is_chapter: true,
                            },
                        },
                        IrOp::AddMarker {
                            marker: Marker {
                                id: "m2".into(),
                                tick: 5 * TICKS_PER_SEC,
                                label: "Hauptteil".into(),
                                is_chapter: true,
                            },
                        },
                    ],
                },
                false,
            )
            .unwrap();

        // 1. 9:16 Reels/Shorts Reframe (1920x1080 -> 1080x1920 cover & fit)
        let snap = engine.project_snapshot();
        let cover_doc = aethercut_mcp::reframe_doc_for_export(
            &snap,
            1080,
            1920,
            FrameRate::FPS_30,
            "cover",
        )
        .unwrap();
        assert_eq!(cover_doc.canvas.width, 1080);
        assert_eq!(cover_doc.canvas.height, 1920);
        let sc = cover_doc.tracks[0].clips[0].transform.scale.evaluate(0);
        // 16:9 / 9:16 = 3.1605 -> cover scales X by ~3.16, Y stays 1.0 (center crop, 0 distortion!)
        assert!((sc[0] - (16.0 / 9.0) / (9.0 / 16.0)).abs() < 0.02);
        assert!((sc[1] - 1.0).abs() < 1e-4);

        let fit_doc = aethercut_mcp::reframe_doc_for_export(
            &snap,
            1080,
            1920,
            FrameRate::FPS_30,
            "fit",
        )
        .unwrap();
        let sf = fit_doc.tracks[0].clips[0].transform.scale.evaluate(0);
        assert!((sf[0] - 1.0).abs() < 1e-4);
        assert!((sf[1] - (9.0 / 16.0) / (16.0 / 9.0)).abs() < 0.02);

        // Odd dimensions rejected
        assert!(
            aethercut_mcp::reframe_doc_for_export(&snap, 1081, 1920, FrameRate::FPS_30, "cover")
                .is_err()
        );

        // 2. Chapters TXT & JSON export
        let (chap_txt, chap_cnt) = engine.export_chapters_text("txt").unwrap();
        assert_eq!(chap_cnt, 2);
        assert!(chap_txt.contains("Intro"));
        assert!(chap_txt.contains("Hauptteil"));
        let (chap_json, _) = engine.export_chapters_text("json").unwrap();
        assert!(chap_json.contains("Hauptteil"));

        // 3. Multi-Cam Sync apply: +500 ms leading delay & +42.5 ppm drift -> aligns at 2.0s - 0.5s = 1.5s!
        let applied = engine
            .timeline_apply_sync_offset("a_cam", "a_mic", 500 * TICKS_PER_MS, Some(42.5), None)
            .unwrap();
        assert_eq!(applied["timeline_start"].as_i64().unwrap(), 1500 * TICKS_PER_MS);
        assert!((applied["drift_ppm"].as_f64().unwrap() - 42.5).abs() < 1e-4);
        let applied_cid = applied["clip_id"].as_str().unwrap().to_string();

        // Large +3000 ms leading delay (2.0s - 3.0s = -1.0s) trims source_in forward by 1.0s at timeline_start = 0!
        let applied_trim = engine
            .timeline_apply_sync_offset(
                "a_cam",
                "a_mic",
                3000 * TICKS_PER_MS,
                Some(42.5),
                Some(&applied_cid),
            )
            .unwrap();
        assert_eq!(applied_trim["timeline_start"].as_i64().unwrap(), 0);
        assert_eq!(applied_trim["source_in"].as_i64().unwrap(), 1000 * TICKS_PER_MS);

        // Unknown explicit clip_id or excessive offset > clip duration must error cleanly
        assert!(
            engine
                .timeline_apply_sync_offset("a_cam", "a_mic", 0, None, Some("nonexistent"))
                .is_err()
        );
        assert!(
            engine
                .timeline_apply_sync_offset(
                    "a_cam",
                    "a_mic",
                    30 * TICKS_PER_SEC,
                    None,
                    Some(&applied_cid)
                )
                .is_err()
        );
        assert_eq!(safe_export_stem("CON.Mp4", "fallback"), "fallback");
    }
}
