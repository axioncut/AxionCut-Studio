import { decodeQoi } from "./qoi";
import { initAdminCenter } from "./admin";
import { initStudioV4, type V4ClipAudio, type V4TransitionSpec } from "./studio_v4";
import { collectClipKeyframeTicks, initKeyframeEditor } from "./keyframes";
import { initAudioEditor, type FullAudioClipLike } from "./audio_editor";
import { initCaptionsStudio } from "./captions";
import { initDeliverAndSync } from "./deliver_sync";
import { attachClipTransitionRamps, attachClipVolumeCurveOverlay, initLayoutResizers } from "./layout_resizer";

interface ProjectSummary {
  name: string;
  revision_id: number;
  resolution: [number, number];
  fps: [number, number];
  duration_ticks: number;
  duration_sec: number;
  tracks: Array<{
    id: string;
    name: string;
    kind: string;
    muted?: boolean;
    clips: Array<{
      id: string;
      asset_id: string;
      start_sec: number;
      duration_sec: number;
      j_cut_ms: number;
    }>;
  }>;
}

interface AssetRecord {
  id: string;
  path: string;
  kind: string;
  color_branch: string;
  width: number | null;
  height: number | null;
  is_vfr: boolean;
  duration_ticks: number;
}

interface MarkerRecord {
  id: string;
  tick: number;
  label: string;
  is_chapter: boolean;
}

interface FullClip {
  id: string;
  asset_id: string;
  timeline_start: number;
  duration: number;
  source_in: number;
  blend_mode: string;
  transition_in?: V4TransitionSpec | null;
  transition_out?: V4TransitionSpec | null;
  audio?: V4ClipAudio | null;
  transform: {
    position: unknown;
    scale: unknown;
    rotation_deg?: unknown;
    opacity: unknown;
  };
  fx_graph: {
    nodes: Array<{ id: string; op: string; enabled: boolean; params?: Record<string, unknown> }>;
  };
}

interface FullTrack {
  id: string;
  name: string;
  kind: string;
  muted: boolean;
  locked: boolean;
  clips: FullClip[];
}

interface ProjectDetails {
  name: string;
  revision_id: number;
  canvas?: {
    width: number;
    height: number;
    fps: { num: number; den: number };
  };
  assets: AssetRecord[];
  markers: MarkerRecord[];
  tracks: FullTrack[];
  audio_buses?: Record<
    string,
    {
      gain_db: number;
      muted: boolean;
      sidechain_duck?: {
        enabled: boolean;
        source_bus: string;
        depth_db: number;
        lookahead_ms: number;
      } | null;
    }
  >;
}

interface ReviewComment {
  id: string;
  tick: number;
  x_norm: number;
  y_norm: number;
  text: string;
  author: string;
  resolved: boolean;
}

interface ChromaKeyParams {
  key_color: [number, number, number];
  clip_black: number;
  clip_white: number;
  despill_strength: number;
  choke_px: number;
  light_wrap_intensity: number;
  soft_shadow_opacity: number;
  use_ibk: boolean;
}

interface ChromaMetrics {
  bg_residual_alpha_pct: number;
  fg_core_hole_pct: number;
  edge_spill_score: number;
  fg_coverage_pct: number;
}

interface ColorScopesReport {
  avg_luma_ire: number;
  clipped_highlights_pct: number;
  crushed_blacks_pct: number;
  mean_rgb: [number, number, number];
  luma_histogram_16: number[];
}

interface ColorGradeParams {
  exposure_ev: number;
  contrast: number;
  pivot: number;
  saturation: number;
  temperature: number;
  tint: number;
  lift: [number, number, number];
  gamma: [number, number, number];
  gain: [number, number, number];
}

interface ExportJobInfo {
  job_id: string;
  state: "working" | "completed" | "failed" | "cancelled";
  progress_frames: number;
  total_frames: number;
  output_path: string;
  encoders?: { video_encoder: string; audio_encoder: string; hw_accelerated: boolean } | null;
  audio_report?: { peak_dbfs: number; sample_rate: number; total_frames: number } | null;
  elapsed_ms: number;
  error?: string | null;
}

interface LintIssue {
  code: string;
  severity: "error" | "warning" | "info";
  tick: number | null;
  clip_id: string | null;
  message: string;
  suggested_fix_tool: string | null;
}

interface LintReport {
  error_count: number;
  warning_count: number;
  passed: boolean;
  issues: LintIssue[];
}

type TimelineTool = "select" | "blade";

interface ActiveDrag {
  mode: "move" | "trim-l" | "trim-r";
  clip: FullClip;
  track: FullTrack;
  barEl: HTMLElement;
  pointerId: number;
  startClientX: number;
  startClientY: number;
  origStart: number;
  origDur: number;
  origSourceIn: number;
  lanesWidth: number;
  moved: boolean;
  currentStart: number;
  currentDur: number;
  currentSourceIn: number;
  targetTrackId: string;
}

const TICKS_PER_SEC = 7_056_000_000;
const TICKS_PER_MS = 7_056_000;

// Core DOM elements
const canvas = document.getElementById("preview-canvas") as HTMLCanvasElement;
const ctx = canvas.getContext("2d")!;
const canvasStage = document.getElementById("canvas-stage")!;
const scrubber = document.getElementById("scrubber") as HTMLInputElement;
const tcDisplay = document.getElementById("timecode-display")!;
const durDisplay = document.getElementById("duration-display")!;
const latencyBadge = document.getElementById("latency-badge")!;
const wsStatus = document.getElementById("ws-status")!;
const wsStatusTxt = document.getElementById("ws-status-txt")!;
const projectNameEl = document.getElementById("project-name")!;
const projectSpecEl = document.getElementById("project-spec")!;
const tlProjectLabel = document.getElementById("tl-project-label")!;
const tlStatusHint = document.getElementById("tl-status-hint")!;
const revDisplay = document.getElementById("rev-display")!;
const branchSelect = document.getElementById("branch-select") as HTMLSelectElement;
const viewerModeBadge = document.getElementById("viewer-mode-badge")!;
const activeClipInd = document.getElementById("active-clip-indicator")!;

const upperDeck = document.getElementById("upper-deck")!;
const mediaPoolList = document.getElementById("left-tab-media")!;
const markersList = document.getElementById("left-tab-markers")!;
const mediaCountEl = document.getElementById("media-count")!;
const btnImportMedia = document.getElementById("btn-import-media")!;
const mediaFileInput = document.getElementById("media-file-input") as HTMLInputElement;
const mediaDropBar = document.getElementById("media-drop-bar")!;
const chkImportAutoplace = document.getElementById("chk-import-autoplace") as HTMLInputElement;

const safezoneOverlay = document.getElementById("safezone-overlay")!;
const thirdsOverlay = document.getElementById("thirds-overlay")!;
const pinLayer = document.getElementById("pin-layer")!;
const btnSafezone = document.getElementById("btn-safezone")!;
const btnThirds = document.getElementById("btn-thirds")!;
const btnPinMode = document.getElementById("btn-pin-mode")!;
const zoomSelect = document.getElementById("zoom-select") as HTMLSelectElement;

const btnPlay = document.getElementById("btn-play")!;
const iconPlay = document.getElementById("icon-play")!;
const iconPause = document.getElementById("icon-pause")!;
const btnLoop = document.getElementById("btn-loop")!;
const btnUndo = document.getElementById("btn-undo")!;
const btnRedo = document.getElementById("btn-redo")!;

const btnAudioMute = document.getElementById("btn-audio-mute")!;
const iconVolOn = document.getElementById("icon-vol-on")!;
const iconVolOff = document.getElementById("icon-vol-off")!;
const masterVolumeSlider = document.getElementById("master-volume") as HTMLInputElement;
const audioVuCanvas = document.getElementById("audio-vu-canvas") as HTMLCanvasElement;
const audioStatePill = document.getElementById("audio-state-pill")!;

const tlToolSelect = document.getElementById("tl-tool-select")!;
const tlToolBlade = document.getElementById("tl-tool-blade")!;
const tlToolSnap = document.getElementById("tl-tool-snap")!;
const tlBtnDelete = document.getElementById("tl-btn-delete")!;
const btnAddVideoTrack = document.getElementById("btn-add-video-track")!;
const btnAddAudioTrack = document.getElementById("btn-add-audio-track")!;

const trackHeadersList = document.getElementById("track-headers-list")!;
const tracksContainer = document.getElementById("tracks-container")!;
const timelineLanesScroll = document.getElementById("timeline-lanes-scroll")!;
const timecodeRuler = document.getElementById("timecode-ruler")!;
const timelineLanesInner = document.getElementById("timeline-lanes-inner")!;
const timelinePlayhead = document.getElementById("timeline-playhead")!;
const playheadCap = document.getElementById("playhead-cap")!;
const snapGuide = document.getElementById("snap-guide")!;
const dragHud = document.getElementById("drag-hud")!;
const tlZoomSlider = document.getElementById("tl-zoom") as HTMLInputElement;
const tlZoomVal = document.getElementById("tl-zoom-val")!;

// Right Inspector elements
const inPosX = document.getElementById("in-pos-x") as HTMLInputElement;
const inPosY = document.getElementById("in-pos-y") as HTMLInputElement;
const inScaleX = document.getElementById("in-scale-x") as HTMLInputElement;
const inScaleY = document.getElementById("in-scale-y") as HTMLInputElement;
const inRot = document.getElementById("in-rot") as HTMLInputElement;
const inOpacity = document.getElementById("in-opacity") as HTMLInputElement;
const btnResetTransform = document.getElementById("btn-reset-transform")!;
const ciTransformNote = document.getElementById("ci-transform-note")!;

const commentsList = document.getElementById("comments-list")!;
const pinCountEl = document.getElementById("pin-count")!;
const composer = document.getElementById("comment-composer")!;
const composerMeta = document.getElementById("composer-meta")!;
const commentInput = document.getElementById("comment-input") as HTMLTextAreaElement;

const chromaActiveToggle = document.getElementById("chroma-active-toggle") as HTMLInputElement;
const chromaClipSelect = document.getElementById("chroma-clip-select") as HTMLSelectElement;
const chromaCommitStatus = document.getElementById("chroma-commit-status")!;
const slClipBlack = document.getElementById("sl-clip-black") as HTMLInputElement;
const slClipWhite = document.getElementById("sl-clip-white") as HTMLInputElement;
const slDespill = document.getElementById("sl-despill") as HTMLInputElement;
const slChoke = document.getElementById("sl-choke") as HTMLInputElement;
const slLightWrap = document.getElementById("sl-lightwrap") as HTMLInputElement;
const slShadow = document.getElementById("sl-shadow") as HTMLInputElement;

const lintCountEl = document.getElementById("lint-count")!;
const lintSummaryEl = document.getElementById("lint-summary")!;
const lintListEl = document.getElementById("lint-list")!;

const scopeHistCanvas = document.getElementById("scope-hist-canvas") as HTMLCanvasElement;
const scopeRgbCanvas = document.getElementById("scope-rgb-canvas") as HTMLCanvasElement;

// Fusion Node-Graph, 3-Way Color Wheels & Deliver Page elements
const fxNodeGraphEl = document.getElementById("fx-node-graph")!;
const btnNodeAddKeyer = document.getElementById("btn-node-add-keyer")!;
const btnNodeAddColor = document.getElementById("btn-node-add-color")!;

const colorClipSelect = document.getElementById("color-clip-select") as HTMLSelectElement;
const btnResetGrade = document.getElementById("btn-reset-grade")!;
const colorCommitStatus = document.getElementById("color-commit-status")!;
const wheelLiftCanvas = document.getElementById("wheel-lift") as HTMLCanvasElement;
const wheelGammaCanvas = document.getElementById("wheel-gamma") as HTMLCanvasElement;
const wheelGainCanvas = document.getElementById("wheel-gain") as HTMLCanvasElement;
const slLiftY = document.getElementById("sl-lift-y") as HTMLInputElement;
const slGammaY = document.getElementById("sl-gamma-y") as HTMLInputElement;
const slGainY = document.getElementById("sl-gain-y") as HTMLInputElement;
const readLiftEl = document.getElementById("read-lift")!;
const readGammaEl = document.getElementById("read-gamma")!;
const readGainEl = document.getElementById("read-gain")!;
const slCgExp = document.getElementById("sl-cg-exp") as HTMLInputElement;
const slCgCon = document.getElementById("sl-cg-con") as HTMLInputElement;
const slCgSat = document.getElementById("sl-cg-sat") as HTMLInputElement;
const slCgTemp = document.getElementById("sl-cg-temp") as HTMLInputElement;
const slCgTint = document.getElementById("sl-cg-tint") as HTMLInputElement;

const expFilenameIn = document.getElementById("exp-filename") as HTMLInputElement;
const expBitrateSel = document.getElementById("exp-bitrate") as HTMLSelectElement;
const expAudioBitrateSel = document.getElementById("exp-audio-bitrate") as HTMLSelectElement;
const expQcPill = document.getElementById("exp-qc-pill")!;
const btnExportStart = document.getElementById("btn-export-start") as HTMLButtonElement;
const btnExportCancel = document.getElementById("btn-export-cancel") as HTMLButtonElement;
const btnExportDownload = document.getElementById("btn-export-download") as HTMLButtonElement;
const expStateBadge = document.getElementById("exp-state-badge")!;
const expProgressFill = document.getElementById("exp-progress-fill")!;
const expFramesTxt = document.getElementById("exp-frames-txt")!;
const expPctTxt = document.getElementById("exp-pct-txt")!;
const expDetailLog = document.getElementById("exp-detail-log")!;

// App state
let summary: ProjectSummary | null = null;
let details: ProjectDetails | null = null;
let comments: ReviewComment[] = [];
let sessionToken = "";
let currentTick = 0;
let playing = false;
let loopPlayback = true;
let pinModeActive = false;
let playRafId: number | null = null;
let playStartWallMs = 0;
let playStartTick = 0;
let playSessionId = 0;

// WebAudio synchronized playback state
let audioCtx: AudioContext | null = null;
let audioGainNode: GainNode | null = null;
let audioAnalyser: AnalyserNode | null = null;
let audioSourceNode: AudioBufferSourceNode | null = null;
let audioRawWavRev: number | null = null;
let audioRawWavBytes: ArrayBuffer | null = null;
let audioRawWavPromise: Promise<ArrayBuffer | null> | null = null;
let audioDecodedRev: number | null = null;
let audioBuffer: AudioBuffer | null = null;
let masterMuted = false;
let masterVolume = 1.0;
let audioPlaybackActive = false;
let playStartCtxTime = 0;
const vuDataBuf = new Float32Array(512);

// Target track & Media Pool Drag-and-Drop state
let selectedTargetTrackId: string | null = null;
let draggedPoolAsset: AssetRecord | null = null;

let ws: WebSocket | null = null;
let wsReady = false;
let wsInFlight = false;
let wsPending: { tick: number; draft: boolean } | null = null;
let httpInFlight = false;
let httpPending: { tick: number; draft: boolean } | null = null;
let settleTimer: number | null = null;
let lastRequestStart = 0;

let pendingPin: { tick: number; x: number; y: number } | null = null;
let selectedClipId: string | null = null;
let isScrubbingTimeline = false;
let activeTool: TimelineTool = "select";
let snappingEnabled = true;
let activeDrag: ActiveDrag | null = null;
let activeRightTab = "video";

let chromaViewMode = "four_up";
let chromaKeyColor: [number, number, number] = [0.14, 0.76, 0.16];
let chromaUseIbk = true;
let chromaPreviewInFlight = false;
let chromaPreviewDirty = false;
let scopeTimer: number | null = null;

// 3-Way Color Wheel state (unit disk dx/dy + master Y per wheel)
const wheelState = {
  lift: { dx: 0, dy: 0, y: 0 },
  gamma: { dx: 0, dy: 0, y: 1 },
  gain: { dx: 0, dy: 0, y: 1 },
};
let colorPreviewInFlight = false;
let colorPreviewDirty = false;

// Async Export / Deliver Page state
let activeExportJobId: string | null = null;
let exportPollTimer: number | null = null;
let completedExportJobId: string | null = null;
let completedExportFilename = "aethercut_export.mp4";

// Caches for zero-flicker timeline thumbnails & audio waveforms (bounded + revoked!)
const MAX_THUMB_CACHE = 300;
const thumbUrlCache = new Map<string, string>();
const thumbPromiseCache = new Map<string, Promise<string | null>>();
const waveformCache = new Map<string, number[]>();
const waveformPromiseCache = new Map<string, Promise<number[] | null>>();

function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function clearProjectMediaCaches() {
  for (const url of thumbUrlCache.values()) {
    URL.revokeObjectURL(url);
  }
  thumbUrlCache.clear();
  thumbPromiseCache.clear();
  waveformCache.clear();
  waveformPromiseCache.clear();
  audioRawWavRev = null;
  audioDecodedRev = null;
  audioBuffer = null;
  deliverSync.resetProjectState();
}

function fpsValue(): number {
  return summary ? summary.fps[0] / summary.fps[1] : 30;
}

function ticksPerFrame(): number {
  if (!summary) return Math.round(TICKS_PER_SEC / 30);
  return Math.round((TICKS_PER_SEC * summary.fps[1]) / summary.fps[0]);
}

function timelineDurationTicks(): number {
  let maxEnd = summary?.duration_ticks ?? 0;
  if (details) {
    for (const tr of details.tracks) {
      for (const c of tr.clips) {
        const end = c.timeline_start + c.duration;
        if (end > maxEnd) maxEnd = end;
      }
    }
  }
  return Math.max(TICKS_PER_SEC, maxEnd);
}

function maxPlayableTick(): number {
  const dur = timelineDurationTicks();
  const tpf = ticksPerFrame();
  return Math.max(0, dur - tpf);
}

function snapTickToFrame(tick: number): number {
  const tpf = ticksPerFrame();
  const clamped = Math.max(0, Math.min(tick, maxPlayableTick()));
  return Math.round(clamped / tpf) * tpf;
}

function tickToFrameIndex(tick: number): number {
  return Math.max(0, Math.round(tick / ticksPerFrame()));
}

function frameIndexToTick(frameIdx: number): number {
  return Math.max(0, Math.min(Math.round(frameIdx * ticksPerFrame()), maxPlayableTick()));
}

function formatTc(tick: number): string {
  const fps = fpsValue();
  const totalSec = Math.max(0, tick / TICKS_PER_SEC);
  const totalFrames = Math.floor(totalSec * fps + 1e-5);
  const fInt = Math.max(1, Math.round(fps));
  const ff = totalFrames % fInt;
  const ss = Math.floor(totalFrames / fInt) % 60;
  const mm = Math.floor(totalFrames / (fInt * 60)) % 60;
  const hh = Math.floor(totalFrames / (fInt * 3600));
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(hh)}:${p(mm)}:${p(ss)}:${p(ff)}`;
}

function basenameOf(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(sessionToken ? { "X-AetherCut-Token": sessionToken } : {}),
  };
  const res = await fetch(url, { ...init, headers });
  if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
  return (await res.json()) as T;
}

function getThumbKey(assetId: string, tick: number, w: number, h: number): string {
  const bucket = Math.floor(Math.max(0, tick) / (50 * TICKS_PER_MS)) * (50 * TICKS_PER_MS);
  return `${assetId}:${bucket}:${w}x${h}`;
}

function loadThumbnailUrl(assetId: string, tick: number, w = 160, h = 90): Promise<string | null> {
  const key = getThumbKey(assetId, tick, w, h);
  const cached = thumbUrlCache.get(key);
  if (cached) return Promise.resolve(cached);
  const inflight = thumbPromiseCache.get(key);
  if (inflight) return inflight;

  const bucket = Math.floor(Math.max(0, tick) / (50 * TICKS_PER_MS)) * (50 * TICKS_PER_MS);
  const url = `/api/thumbnail?asset_id=${encodeURIComponent(assetId)}&tick=${bucket}&w=${w}&h=${h}`;
  const promise = fetch(url, {
    headers: sessionToken ? { "X-AetherCut-Token": sessionToken } : {},
  })
    .then(async (res) => {
      if (!res.ok) return null;
      const blob = await res.blob();
      const objUrl = URL.createObjectURL(blob);
      if (thumbUrlCache.size >= MAX_THUMB_CACHE) {
        const oldestKey = thumbUrlCache.keys().next().value;
        if (oldestKey !== undefined) {
          const oldUrl = thumbUrlCache.get(oldestKey);
          if (oldUrl) URL.revokeObjectURL(oldUrl);
          thumbUrlCache.delete(oldestKey);
        }
      }
      thumbUrlCache.set(key, objUrl);
      return objUrl;
    })
    .catch(() => null)
    .finally(() => {
      thumbPromiseCache.delete(key);
    });
  thumbPromiseCache.set(key, promise);
  return promise;
}

function loadWaveformPeaks(assetId: string, bins = 160): Promise<number[] | null> {
  const key = `${assetId}:${bins}`;
  const cached = waveformCache.get(key);
  if (cached) return Promise.resolve(cached);
  const inflight = waveformPromiseCache.get(key);
  if (inflight) return inflight;

  const promise = fetchJson<{ peaks: number[] }>(
    `/api/waveform?asset_id=${encodeURIComponent(assetId)}&bins=${bins}`,
  )
    .then((data) => {
      waveformCache.set(key, data.peaks);
      return data.peaks;
    })
    .catch(() => null)
    .finally(() => {
      waveformPromiseCache.delete(key);
    });
  waveformPromiseCache.set(key, promise);
  return promise;
}

function drawWaveformCanvas(c: HTMLCanvasElement, peaks: number[]) {
  const w = c.width;
  const h = c.height;
  const g = c.getContext("2d");
  if (!g || peaks.length === 0) return;
  g.clearRect(0, 0, w, h);
  const midY = h * 0.44;
  const maxAmp = h * 0.36;
  const barW = w / peaks.length;

  g.fillStyle = "rgba(94, 234, 212, 0.55)";
  for (let i = 0; i < peaks.length; i++) {
    const amp = Math.max(1.5, peaks[i] * maxAmp);
    const x = i * barW;
    g.fillRect(x, midY - amp, Math.max(1, barW - 0.6), amp * 2);
  }
  g.strokeStyle = "rgba(153, 246, 228, 0.35)";
  g.lineWidth = 1;
  g.beginPath();
  g.moveTo(0, midY);
  g.lineTo(w, midY);
  g.stroke();
}

function drawQoiToCanvas(qoiBytes: Uint8Array) {
  const decoded = decodeQoi(qoiBytes);
  if (canvas.width !== decoded.width || canvas.height !== decoded.height) {
    canvas.width = decoded.width;
    canvas.height = decoded.height;
  }
  ctx.putImageData(
    new ImageData(decoded.rgba, decoded.width, decoded.height),
    0,
    0,
  );
  applyViewerZoom();
}

function applyViewerZoom() {
  const z = zoomSelect.value;
  if (z === "fit") {
    canvas.style.width = "";
    canvas.style.height = "";
    canvas.style.maxWidth = "100%";
    canvas.style.maxHeight = "calc(100vh - 415px)";
  } else {
    const baseW = summary ? summary.resolution[0] : canvas.width;
    const baseH = summary ? summary.resolution[1] : canvas.height;
    const scale = Number(z) / 100;
    canvas.style.maxWidth = "none";
    canvas.style.maxHeight = "none";
    canvas.style.width = `${Math.round(baseW * scale)}px`;
    canvas.style.height = `${Math.round(baseH * scale)}px`;
  }
}

function setStatusHint(msg: string) {
  tlStatusHint.textContent = msg;
}

let scrubPreviewWidth = 960;
let lastStudioPage = "edit";

const adminCtrl = initAdminCenter({
  getToken: () => sessionToken,
  onClose: () => {
    document.querySelectorAll<HTMLButtonElement>(".page-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.page === lastStudioPage);
    });
  },
  onConfigApplied: (cfg) => {
    scrubPreviewWidth = cfg.hardware.scrub_preview_width || 960;
    const vb = String(Math.round(cfg.hardware.default_video_bitrate_mbps));
    if (Array.from(expBitrateSel.options).some((o) => o.value === vb)) {
      expBitrateSel.value = vb;
    }
    const ab = String(cfg.hardware.default_audio_bitrate_kbps);
    if (Array.from(expAudioBitrateSel.options).some((o) => o.value === ab)) {
      expAudioBitrateSel.value = ab;
    }
  },
});

async function bootstrap() {
  const boot = await fetchJson<{ token: string; branches: [string, number][]; active_branch: string }>("/api/bootstrap");
  sessionToken = boot.token;
  branchSelect.innerHTML = "";
  for (const [bName] of boot.branches) {
    const opt = document.createElement("option");
    opt.value = bName;
    opt.textContent = bName;
    if (bName === boot.active_branch) opt.selected = true;
    branchSelect.appendChild(opt);
  }
  btnLoop.classList.toggle("active", loopPlayback);
  updateToolButtons();
  await refreshState();
  void adminCtrl.load();
  connectWebSocket();
}

let refreshEpoch = 0;

async function refreshState() {
  const epoch = ++refreshEpoch;
  const [nextSummary, nextDetails, nextComments] = await Promise.all([
    fetchJson<ProjectSummary>("/api/summary"),
    fetchJson<ProjectDetails>("/api/project"),
    fetchJson<ReviewComment[]>("/api/comments"),
  ]);
  if (epoch !== refreshEpoch) return;
  summary = nextSummary;
  details = nextDetails;
  comments = nextComments;

  const fpsStr = fpsValue().toFixed(2);
  projectNameEl.textContent = summary.name;
  tlProjectLabel.textContent = `${summary.name} (${summary.tracks.length} Tracks)`;
  projectSpecEl.textContent = `${summary.resolution[0]}×${summary.resolution[1]} · ${fpsStr} fps · Rec.709`;
  revDisplay.textContent = `REV ${summary.revision_id}`;

  const durTicks = timelineDurationTicks();
  durDisplay.textContent = formatTc(durTicks);

  // Scrubber uses frame indices (0 .. totalFrames-1) to avoid browser int32 range glitches!
  const maxFrame = tickToFrameIndex(maxPlayableTick());
  scrubber.min = "0";
  scrubber.max = String(Math.max(1, maxFrame));
  scrubber.step = "1";

  currentTick = snapTickToFrame(currentTick);

  populateChromaClips();
  populateColorClips();
  renderFxNodeGraph();
  renderMediaPool();
  renderMarkers();
  renderTimeline();
  refreshSelectedClipInspector();
  renderComments();
  void runLinter();
  updatePlayheadUi(currentTick);
  requestFrame(currentTick, { draft: false });
  void preloadAudioMixBytes(summary.revision_id);
}

// ============================================================================
// LIVE WEBAUDIO PLAYBACK ENGINE (48 kHz Multi-Track Mix synced to Timeline)
// ============================================================================

function ensureAudioContext(): AudioContext {
  if (!audioCtx) {
    const AudioCtxCtor = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    audioCtx = new AudioCtxCtor();
    audioGainNode = audioCtx.createGain();
    audioAnalyser = audioCtx.createAnalyser();
    audioAnalyser.fftSize = 512;
    audioAnalyser.smoothingTimeConstant = 0.65;
    audioGainNode.gain.value = masterMuted ? 0 : masterVolume;
    audioGainNode.connect(audioAnalyser);
    audioAnalyser.connect(audioCtx.destination);
  }
  return audioCtx;
}

function updateAudioUiIndicators(loading = false) {
  btnAudioMute.classList.toggle("muted", masterMuted);
  iconVolOn.classList.toggle("hidden", masterMuted);
  iconVolOff.classList.toggle("hidden", !masterMuted);
  audioStatePill.classList.remove("muted", "loading");
  if (masterMuted) {
    audioStatePill.textContent = "STUMM";
    audioStatePill.classList.add("muted");
  } else if (loading) {
    audioStatePill.textContent = "MIX…";
    audioStatePill.classList.add("loading");
  } else if (audioBuffer || audioRawWavBytes) {
    audioStatePill.textContent = "48kHz";
  } else {
    audioStatePill.textContent = "AUDIO";
  }
}

function applyMasterGain() {
  if (audioGainNode && audioCtx) {
    const target = masterMuted ? 0 : masterVolume;
    audioGainNode.gain.setTargetAtTime(target, audioCtx.currentTime, 0.015);
  }
  updateAudioUiIndicators(false);
}

let audioMasterBypassAb = false;

async function preloadAudioMixBytes(rev: number): Promise<ArrayBuffer | null> {
  if (audioRawWavRev === rev && audioRawWavBytes) {
    return audioRawWavBytes;
  }
  if (audioRawWavPromise && audioRawWavRev === rev) {
    return audioRawWavPromise;
  }
  audioRawWavRev = rev;
  audioRawWavBytes = null;
  if (audioDecodedRev !== rev) {
    audioBuffer = null;
    audioDecodedRev = null;
  }
  updateAudioUiIndicators(true);

  const abParam = audioMasterBypassAb ? "&bypass_master=1" : "";
  const p = fetch(`/api/audio/mix?rev=${rev}${abParam}`, {
    headers: sessionToken ? { "X-AetherCut-Token": sessionToken } : {},
  })
    .then(async (res) => {
      if (!res.ok) return null;
      const buf = await res.arrayBuffer();
      if (audioRawWavRev === rev) {
        audioRawWavBytes = buf;
        // If AudioContext already exists, decode right away so next Play is instant
        if (audioCtx) {
          try {
            audioBuffer = await audioCtx.decodeAudioData(buf.slice(0));
            audioDecodedRev = rev;
          } catch {
            // decode will be retried on Play
          }
        }
        updateAudioUiIndicators(false);
      }
      return buf;
    })
    .catch(() => {
      updateAudioUiIndicators(false);
      return null;
    })
    .finally(() => {
      if (audioRawWavRev === rev) {
        audioRawWavPromise = null;
      }
    });
  audioRawWavPromise = p;
  return p;
}

async function ensureDecodedAudioBuffer(): Promise<AudioBuffer | null> {
  if (!summary) return null;
  const rev = summary.revision_id;
  if (audioBuffer && audioDecodedRev === rev) {
    return audioBuffer;
  }
  const ctxAudio = ensureAudioContext();
  const raw = await preloadAudioMixBytes(rev);
  if (!raw) return null;
  try {
    const decoded = await ctxAudio.decodeAudioData(raw.slice(0));
    audioBuffer = decoded;
    audioDecodedRev = rev;
    updateAudioUiIndicators(false);
    return decoded;
  } catch (err) {
    setStatusHint(`Audio-Dekodierung fehlgeschlagen: ${String(err)}`);
    return null;
  }
}

function stopAudioSource() {
  audioPlaybackActive = false;
  if (audioSourceNode) {
    try {
      audioSourceNode.onended = null;
      audioSourceNode.stop();
      audioSourceNode.disconnect();
    } catch {
      // already stopped
    }
    audioSourceNode = null;
  }
  drawVuMeter(0);
}

async function startSyncedAudio(sessionId: number, explicitStartSec?: number) {
  const ctxAudio = ensureAudioContext();
  if (ctxAudio.state === "suspended") {
    try {
      await ctxAudio.resume();
    } catch {
      // ignore
    }
  }
  const buf = await ensureDecodedAudioBuffer();
  if (!playing || sessionId !== playSessionId || !buf || !audioGainNode) return;

  stopAudioSource();
  const offsetSec = Math.max(0, explicitStartSec ?? (currentTick / TICKS_PER_SEC));
  if (offsetSec >= buf.duration - 0.005) {
    return;
  }

  const src = ctxAudio.createBufferSource();
  src.buffer = buf;
  src.connect(audioGainNode);
  src.onended = () => {
    if (audioSourceNode === src) {
      audioSourceNode = null;
      audioPlaybackActive = false;
    }
  };

  try {
    src.start(0, offsetSec);
    audioSourceNode = src;
    playStartCtxTime = ctxAudio.currentTime;
    playStartTick = Math.round(offsetSec * TICKS_PER_SEC);
    playStartWallMs = performance.now();
    audioPlaybackActive = true;
  } catch {
    audioPlaybackActive = false;
  }
}

function drawVuMeter(level01: number) {
  const g = audioVuCanvas.getContext("2d");
  if (!g) return;
  const w = audioVuCanvas.width;
  const h = audioVuCanvas.height;
  g.fillStyle = "#07080a";
  g.fillRect(0, 0, w, h);

  const clamped = Math.max(0, Math.min(1, level01));
  const segs = 12;
  const gap = 1;
  const segW = (w - gap * (segs + 1)) / segs;
  const lit = Math.round(clamped * segs);
  for (let i = 0; i < segs; i++) {
    const x = gap + i * (segW + gap);
    if (i < lit) {
      g.fillStyle = i >= 10 ? "#ef4444" : i >= 7 ? "#f59e0b" : "#34c77b";
    } else {
      g.fillStyle = "#191c22";
    }
    g.fillRect(x, 2, segW, h - 4);
  }
}

function updateLiveVuMeter() {
  if (!audioAnalyser || !audioPlaybackActive || masterMuted) {
    drawVuMeter(0);
    return;
  }
  audioAnalyser.getFloatTimeDomainData(vuDataBuf);
  let peak = 0;
  for (let i = 0; i < vuDataBuf.length; i++) {
    const a = Math.abs(vuDataBuf[i]);
    if (a > peak) peak = a;
  }
  // Map dBFS (-48..0 dB) smoothly to 0..1
  const db = peak > 1e-6 ? 20 * Math.log10(peak) : -60;
  const norm = Math.max(0, Math.min(1, (db + 48) / 48));
  drawVuMeter(norm);
}

function findClipAndTrack(clipId: string | null): { clip: FullClip; track: FullTrack } | null {
  if (!clipId || !details) return null;
  for (const track of details.tracks) {
    const clip = track.clips.find((c) => c.id === clipId);
    if (clip) return { clip, track };
  }
  return null;
}

function renderMediaPool() {
  mediaPoolList.innerHTML = "";
  if (!details) return;
  mediaCountEl.textContent = String(details.assets.length);

  for (const asset of details.assets) {
    const item = document.createElement("div");
    const k = asset.kind.toLowerCase();
    item.className = `media-item kind-${k}`;
    item.draggable = true;
    const fname = basenameOf(asset.path);
    const dim = asset.width && asset.height ? `${asset.width}×${asset.height}` : "Audio 48kHz";
    const dur = `${(asset.duration_ticks / TICKS_PER_SEC).toFixed(1)}s`;

    item.addEventListener("dragstart", (e) => {
      draggedPoolAsset = asset;
      item.classList.add("dragging-asset");
      if (e.dataTransfer) {
        e.dataTransfer.effectAllowed = "copy";
        e.dataTransfer.setData("application/x-aethercut-asset", asset.id);
        e.dataTransfer.setData("text/plain", asset.id);
      }
      setStatusHint(`„${fname}“ auf eine ${k === "audio" ? "Audio-Spur (A)" : "Video-Spur (V)"} ziehen`);
    });
    item.addEventListener("dragend", () => {
      draggedPoolAsset = null;
      item.classList.remove("dragging-asset");
      document.querySelectorAll(".track-lane.drop-target, .track-lane.drop-target-audio").forEach((el) => {
        el.classList.remove("drop-target", "drop-target-audio");
      });
    });

    const thumbBox = document.createElement("div");
    thumbBox.className = "media-thumb-box";
    if (k === "audio") {
      thumbBox.innerHTML = `<span class="media-thumb-audio">WAV</span>`;
    } else {
      const img = document.createElement("img");
      img.alt = asset.id;
      const sampleTick = k === "video" ? Math.min(asset.duration_ticks / 4, TICKS_PER_SEC) : 0;
      const cached = thumbUrlCache.get(getThumbKey(asset.id, sampleTick, 128, 72));
      if (cached) {
        img.src = cached;
      } else {
        void loadThumbnailUrl(asset.id, sampleTick, 128, 72).then((u) => {
          if (u) img.src = u;
        });
      }
      thumbBox.appendChild(img);
    }

    const info = document.createElement("div");
    info.className = "media-info";
    info.innerHTML = `
      <div class="media-top">
        <span class="media-name" title="${escapeHtml(asset.path)}">${escapeHtml(asset.id)}</span>
        <div class="media-actions">
          ${asset.is_vfr ? `<span class="media-tag vfr">VFR</span>` : ""}
          <span class="media-tag">${escapeHtml(asset.kind.toUpperCase())}</span>
        </div>
      </div>
      <div class="media-meta" title="${escapeHtml(fname)}">${escapeHtml(fname)} · ${escapeHtml(dim)} · ${escapeHtml(dur)}</div>
    `;

    const addBtn = document.createElement("button");
    addBtn.className = "media-add-btn";
    addBtn.textContent = "+";
    addBtn.title = `„${asset.id}“ an Playhead-Position (${formatTc(currentTick)}) auf Timeline einfügen`;
    addBtn.addEventListener("click", async (e) => {
      e.stopPropagation();
      await placeAssetOnTimeline(asset);
    });
    info.querySelector(".media-actions")!.appendChild(addBtn);

    item.appendChild(thumbBox);
    item.appendChild(info);

    // Click media item -> jump to first clip using this asset & select it
    item.addEventListener("click", () => {
      if (!details) return;
      for (const tr of details.tracks) {
        const hit = tr.clips.find((c) => c.asset_id === asset.id);
        if (hit) {
          stopPlayback();
          selectedClipId = hit.id;
          refreshSelectedClipInspector();
          renderTimeline();
          requestFrame(hit.timeline_start + Math.min(ticksPerFrame() * 2, Math.floor(hit.duration / 2)), { draft: false });
          setStatusHint(`Zu Clip ${hit.id} (${fname}) gesprungen`);
          return;
        }
      }
      setStatusHint(`Asset ${asset.id} liegt noch nicht auf der Timeline (+ klicken zum Einfügen)`);
    });

    mediaPoolList.appendChild(item);
  }
}

async function placeAssetOnTimeline(asset: AssetRecord, explicitTrackId?: string, explicitStartTick?: number) {
  if (!details) return;
  const isAudio = asset.kind.toLowerCase() === "audio";
  const targetTrack =
    (explicitTrackId ? details.tracks.find((t) => t.id === explicitTrackId) : undefined) ??
    (selectedTargetTrackId
      ? details.tracks.find((t) => t.id === selectedTargetTrackId && (t.kind === "audio") === isAudio)
      : undefined) ??
    details.tracks.find((t) => (t.kind === "audio") === isAudio);

  stopPlayback();
  try {
    let trackId = targetTrack?.id;
    let trackName = targetTrack?.name ?? (isAudio ? "Audio" : "Video");
    if (!trackId) {
      const added = await fetchJson<{ track_id: string; name: string }>("/api/track/add", {
        method: "POST",
        body: JSON.stringify({ kind: isAudio ? "audio" : "video" }),
      });
      trackId = added.track_id;
      trackName = added.name;
    }
    const startTick = explicitStartTick !== undefined ? Math.max(0, explicitStartTick) : currentTick;
    await fetchJson("/api/timeline/place", {
      method: "POST",
      body: JSON.stringify({
        track_id: trackId,
        asset_id: asset.id,
        timeline_start: startTick,
      }),
    });
    selectedTargetTrackId = trackId;
    setStatusHint(`„${basenameOf(asset.path)}“ auf ${trackName} @ ${formatTc(startTick)} eingefügt`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Einfügen fehlgeschlagen: ${String(err)}`);
  }
}

async function addTrack(kind: "video" | "audio") {
  stopPlayback();
  try {
    const res = await fetchJson<{ track_id: string; name: string }>("/api/track/add", {
      method: "POST",
      body: JSON.stringify({ kind }),
    });
    selectedTargetTrackId = res.track_id;
    setStatusHint(`Neue ${kind === "audio" ? "Audio" : "Video"}-Spur „${res.name}“ angelegt`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Spur anlegen fehlgeschlagen: ${String(err)}`);
  }
}

async function deleteTrack(track: FullTrack) {
  if (track.clips.length > 0) {
    const ok = window.confirm(
      `Spur „${track.name}“ enthält ${track.clips.length} Clip(s). Wirklich löschen? (Mit Ctrl+Z rückgängig machbar)`,
    );
    if (!ok) return;
  }
  stopPlayback();
  try {
    await fetchJson("/api/track/delete", {
      method: "POST",
      body: JSON.stringify({ track_id: track.id }),
    });
    if (selectedTargetTrackId === track.id) selectedTargetTrackId = null;
    setStatusHint(`Spur „${track.name}“ gelöscht (Ctrl+Z zum Rückgängigmachen)`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Spur löschen fehlgeschlagen: ${String(err)}`);
  }
}

async function uploadMediaFiles(
  files: FileList | File[],
  opts?: { autoPlace?: boolean; targetTrackId?: string; timelineStart?: number },
) {
  const list = Array.from(files);
  if (list.length === 0) return;
  stopPlayback();
  const autoPlace = opts?.autoPlace ?? chkImportAutoplace.checked;
  let importedCount = 0;
  let lastError: string | null = null;

  for (const file of list) {
    setStatusHint(`Importiere „${file.name}“…`);
    try {
      const headers: Record<string, string> = {
        "Content-Type": "application/octet-stream",
        "X-File-Name": encodeURIComponent(file.name),
        "X-Auto-Place": autoPlace ? "true" : "false",
        "X-Timeline-Start": String(opts?.timelineStart ?? currentTick),
        ...(sessionToken ? { "X-AetherCut-Token": sessionToken } : {}),
      };
      if (opts?.targetTrackId) {
        headers["X-Target-Track"] = opts.targetTrackId;
      } else if (selectedTargetTrackId && details) {
        // Let backend check target track only when kind matches; otherwise let backend auto-pick
        const tr = details.tracks.find((t) => t.id === selectedTargetTrackId);
        const lower = file.name.toLowerCase();
        const fileLooksAudio = /\.(wav|mp3|flac|ogg|m4a|aac|opus)$/.test(lower);
        if (tr && (tr.kind === "audio") === fileLooksAudio) {
          headers["X-Target-Track"] = tr.id;
        }
      }
      const res = await fetch("/api/media/upload", {
        method: "POST",
        headers,
        body: file,
      });
      if (!res.ok) {
        throw new Error(await res.text());
      }
      importedCount += 1;
    } catch (err) {
      lastError = `${file.name}: ${String(err)}`;
    }
  }

  if (importedCount > 0) {
    setStatusHint(
      importedCount === 1
        ? `„${list[0].name}“ importiert${autoPlace ? " & auf Timeline gelegt" : " (im Media Pool)"}`
        : `${importedCount} Dateien importiert${autoPlace ? " & auf Timeline gelegt" : ""}`,
    );
    await refreshState();
  }
  if (lastError) {
    setStatusHint(`Import-Fehler: ${lastError}`);
  }
}

function renderMarkers() {
  markersList.innerHTML = "";
  if (!details || details.markers.length === 0) {
    markersList.innerHTML = `<div class="empty-hint">Keine Kapitelmarker im Projekt.</div>`;
    return;
  }
  const sorted = [...details.markers].sort((a, b) => a.tick - b.tick);
  for (const m of sorted) {
    const row = document.createElement("div");
    row.className = "marker-item";
    row.innerHTML = `
      <span class="marker-flag"></span>
      <div style="flex:1;min-width:0">
        <div class="media-name">${escapeHtml(m.label)}</div>
        <div class="media-meta">${formatTc(m.tick)}</div>
      </div>
    `;
    row.addEventListener("click", () => {
      stopPlayback();
      requestFrame(m.tick, { draft: false });
    });
    markersList.appendChild(row);
  }
}

function collectSnapPoints(excludeClipId?: string): number[] {
  const pts: number[] = [0, currentTick];
  if (details) {
    for (const m of details.markers) pts.push(m.tick);
    for (const tr of details.tracks) {
      for (const c of tr.clips) {
        if (c.id === excludeClipId) continue;
        pts.push(c.timeline_start, c.timeline_start + c.duration);
      }
    }
  }
  return pts;
}

function applyMagneticSnap(
  candidateTick: number,
  lanesWidth: number,
  excludeClipId?: string,
  secondaryEdgeOffset?: number,
): { tick: number; snappedAt: number | null } {
  if (!snappingEnabled) return { tick: Math.max(0, candidateTick), snappedAt: null };
  const durTicks = timelineDurationTicks();
  const thresholdTicks = (10 / Math.max(1, lanesWidth)) * durTicks;
  const pts = collectSnapPoints(excludeClipId);

  let bestTick = Math.max(0, candidateTick);
  let bestDist = thresholdTicks + 1;
  let snappedAt: number | null = null;

  for (const pt of pts) {
    const dStart = Math.abs(candidateTick - pt);
    if (dStart < bestDist) {
      bestDist = dStart;
      bestTick = Math.max(0, pt);
      snappedAt = pt;
    }
    if (secondaryEdgeOffset !== undefined) {
      const endCand = candidateTick + secondaryEdgeOffset;
      const dEnd = Math.abs(endCand - pt);
      if (dEnd < bestDist) {
        bestDist = dEnd;
        bestTick = Math.max(0, pt - secondaryEdgeOffset);
        snappedAt = pt;
      }
    }
  }

  return { tick: bestTick, snappedAt };
}

function showSnapGuide(tick: number | null) {
  if (tick === null) {
    snapGuide.classList.add("hidden");
    return;
  }
  const pct = Math.max(0, Math.min(100, (tick / timelineDurationTicks()) * 100));
  snapGuide.style.left = `${pct}%`;
  snapGuide.classList.remove("hidden");
}

function showDragHud(clientX: number, clientY: number, text: string | null) {
  if (!text) {
    dragHud.classList.add("hidden");
    return;
  }
  dragHud.textContent = text;
  dragHud.style.left = `${Math.min(window.innerWidth - 260, clientX + 14)}px`;
  dragHud.style.top = `${Math.max(8, clientY - 34)}px`;
  dragHud.classList.remove("hidden");
}

let isRenderingTimeline = false;

function renderTimeline() {
  const savedScrollTop = timelineLanesScroll.scrollTop;
  const savedScrollLeft = timelineLanesScroll.scrollLeft;
  isRenderingTimeline = true;
  try {
    if (!summary || !details) {
      trackHeadersList.replaceChildren();
      tracksContainer.replaceChildren();
      timecodeRuler.replaceChildren();
      return;
    }

    const rulerFrag = document.createDocumentFragment();
    const headersFrag = document.createDocumentFragment();
    const lanesFrag = document.createDocumentFragment();

    const totalTicks = timelineDurationTicks();
    const totalSec = totalTicks / TICKS_PER_SEC;
    const zoomPct = Number(tlZoomSlider.value);
    timelineLanesInner.style.width = `${zoomPct}%`;

    const lanesWidthPx = Math.max(600, timelineLanesInner.getBoundingClientRect().width || timelineLanesScroll.clientWidth * (zoomPct / 100));

    // Render Adaptive Ruler Ticks (zero overlapping HH:MM:SS:FF labels at any zoom/duration!)
    const pxPerSec = lanesWidthPx / Math.max(0.1, totalSec);
    const majorSteps = [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600];
    const majorSec = majorSteps.find((st) => st * pxPerSec >= 84) ?? 600;
    const minorDiv = majorSec >= 10 ? 5 : 2;
    const minorSec = majorSec / minorDiv;
    const drawMinors = minorSec * pxPerSec >= 14;
    const stepSec = drawMinors ? minorSec : majorSec;
    const maxTicks = Math.min(2000, Math.ceil(totalSec / stepSec));
    for (let idx = 0; idx <= maxTicks; idx++) {
      const s = idx * stepSec;
      if (s > totalSec + 0.0001) break;
      const pct = Math.min(100, (s / totalSec) * 100);
      const isMajor = !drawMinors || idx % minorDiv === 0;
      const tickEl = document.createElement("div");
      tickEl.className = `ruler-tick ${isMajor ? "major" : "minor"}`;
      tickEl.style.left = `${pct}%`;
      rulerFrag.appendChild(tickEl);
      if (isMajor && s * pxPerSec <= lanesWidthPx - 76) {
        const lbl = document.createElement("span");
        lbl.className = "ruler-label";
        lbl.style.left = `${pct}%`;
        lbl.textContent = formatTc(Math.round(s * TICKS_PER_SEC));
        rulerFrag.appendChild(lbl);
      }
    }

    // Chapter marker diamonds in ruler
    for (const m of details.markers) {
      const pct = Math.max(0, Math.min(100, (m.tick / totalTicks) * 100));
      const flag = document.createElement("div");
      flag.className = "ruler-marker";
      flag.style.left = `${pct}%`;
      flag.title = `${m.label} (${formatTc(m.tick)})`;
      flag.addEventListener("pointerdown", (e) => {
        e.stopPropagation();
        stopPlayback();
        requestFrame(m.tick, { draft: false });
      });
      rulerFrag.appendChild(flag);
    }

  // Order tracks like DaVinci Resolve: Video Vn..V1 top-to-bottom, then Audio A1..An
  const videoTracks = details.tracks
    .filter((t) => t.kind !== "audio")
    .map((t, idx) => ({ track: t, badge: `V${idx + 1}`, isAudio: false }))
    .reverse();
  const audioTracks = details.tracks
    .filter((t) => t.kind === "audio")
    .map((t, idx) => ({ track: t, badge: `A${idx + 1}`, isAudio: true }));
  const ordered = [...videoTracks, ...audioTracks];

  const assetMap = new Map(details.assets.map((a) => [a.id, a]));

  // Detect if a single track in a group is soloed (i.e. all others in same group muted)
  const isTrackSoloed = (track: FullTrack, isAudio: boolean) => {
    const group = details!.tracks.filter((t) => (t.kind === "audio") === isAudio);
    if (group.length <= 1) return false;
    return !track.muted && group.every((t) => t.id === track.id || t.muted);
  };

  for (const { track, badge, isAudio } of ordered) {
    const soloed = isTrackSoloed(track, isAudio);

    // Left Header Row
    const trackH = layoutMgr.getTrackHeight(track.id, isAudio);
    const hdr = document.createElement("div");
    hdr.className = `track-hdr-row ${isAudio ? "audio-row" : ""} ${track.muted ? "muted" : ""} ${selectedTargetTrackId === track.id ? "target-track" : ""}`;
    hdr.style.height = `${trackH}px`;
    hdr.title = `Klicken = Zielspur · Unteren Rand ziehen = Spur-Höhe ändern`;
    hdr.innerHTML = `
      <span class="track-badge ${isAudio ? "audio" : ""}">${escapeHtml(badge)}</span>
      <span class="track-hdr-name" title="${escapeHtml(track.name)}">${escapeHtml(track.name)}</span>
      <div class="track-ms">
        ${isAudio ? `<button class="ms-pill audio-ed-pill" data-act="audio-edit" title="Audio-Editor Popup-Fenster für diese Spur öffnen">♪</button>` : ""}
        <button class="ms-pill ${track.muted ? "active-m" : ""}" data-act="mute" title="Track stumm/ausblenden">M</button>
        <button class="ms-pill ${soloed ? "active-s" : ""}" data-act="solo" title="Track Solo">S</button>
        <button class="ms-pill del-pill" data-act="delete" title="Spur entfernen">×</button>
      </div>
    `;
    const btnAudioEd = hdr.querySelector<HTMLButtonElement>('[data-act="audio-edit"]');
    const btnM = hdr.querySelector<HTMLButtonElement>('[data-act="mute"]')!;
    const btnS = hdr.querySelector<HTMLButtonElement>('[data-act="solo"]')!;
    const btnDel = hdr.querySelector<HTMLButtonElement>('[data-act="delete"]')!;

    if (btnAudioEd) {
      btnAudioEd.addEventListener("click", (e) => {
        e.stopPropagation();
        const firstClip = track.clips[0];
        if (firstClip) {
          selectClip(firstClip, track, assetMap.get(firstClip.asset_id) ?? null);
          audioEditor.open(firstClip.id);
        } else {
          audioEditor.open(null);
        }
      });
    }

    hdr.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("button")) return;
      selectedTargetTrackId = track.id;
      document.querySelectorAll<HTMLElement>(".track-hdr-row").forEach((r) => {
        r.classList.remove("target-track");
      });
      hdr.classList.add("target-track");
      setStatusHint(`Zielspur gewählt: ${badge} · ${track.name}`);
    });

    btnM.addEventListener("click", async (e) => {
      e.stopPropagation();
      stopPlayback();
      try {
        await fetchJson("/api/track/mute", {
          method: "POST",
          body: JSON.stringify({ track_id: track.id, muted: !track.muted }),
        });
        setStatusHint(`Track ${track.name}: ${!track.muted ? "Stumm/Aus" : "Aktiv"}`);
        await refreshState();
      } catch (err) {
        setStatusHint(`Track-Mute-Fehler: ${String(err)}`);
      }
    });

    btnS.addEventListener("click", async (e) => {
      e.stopPropagation();
      if (!details) return;
      stopPlayback();
      try {
        await fetchJson("/api/track/solo", {
          method: "POST",
          body: JSON.stringify({ track_id: track.id }),
        });
        setStatusHint(soloed ? "Solo aufgehoben" : `Solo aktiv: ${track.name}`);
        await refreshState();
      } catch (err) {
        setStatusHint(`Track-Solo-Fehler: ${String(err)}`);
      }
    });

    btnDel.addEventListener("click", async (e) => {
      e.stopPropagation();
      await deleteTrack(track);
    });

    headersFrag.appendChild(hdr);

    // Right Clip Lane (accepts Media Pool Drag & Drop + external Explorer file drops!)
    const lane = document.createElement("div");
    lane.className = `track-lane ${isAudio ? "audio-lane" : ""} ${track.muted ? "muted" : ""}`;
    lane.style.height = `${trackH}px`;
    lane.dataset.trackId = track.id;
    lane.dataset.trackKind = isAudio ? "audio" : "video";
    layoutMgr.attachTrackResizeHandle(hdr, lane, track.id, isAudio);

    lane.addEventListener("dragover", (e) => {
      const hasFiles = e.dataTransfer?.types?.includes("Files") ?? false;
      const poolAsset = draggedPoolAsset;
      if (poolAsset) {
        const assetIsAudio = poolAsset.kind.toLowerCase() === "audio";
        if (assetIsAudio !== isAudio) return;
      } else if (!hasFiles) {
        return;
      }
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
      lane.classList.add(isAudio ? "drop-target-audio" : "drop-target");
    });
    lane.addEventListener("dragleave", () => {
      lane.classList.remove("drop-target", "drop-target-audio");
    });
    lane.addEventListener("drop", async (e) => {
      e.preventDefault();
      lane.classList.remove("drop-target", "drop-target-audio");
      const rect = timelineLanesInner.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
      const dropTick = snapTickToFrame(Math.round(ratio * totalTicks));

      if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
        await uploadMediaFiles(e.dataTransfer.files, {
          autoPlace: true,
          targetTrackId: track.id,
          timelineStart: dropTick,
        });
        return;
      }
      const assetId = e.dataTransfer?.getData("application/x-aethercut-asset") || draggedPoolAsset?.id;
      if (!assetId || !details) return;
      const asset = details.assets.find((a) => a.id === assetId);
      if (!asset) return;
      const assetIsAudio = asset.kind.toLowerCase() === "audio";
      if (assetIsAudio !== isAudio) {
        setStatusHint(
          `Inkompatible Spur: ${assetIsAudio ? "Audio-Clips gehören auf Audio-Spuren (A)" : "Video/Bild-Clips gehören auf Video-Spuren (V)"}`,
        );
        return;
      }
      await placeAssetOnTimeline(asset, track.id, dropTick);
    });

    for (const clip of track.clips) {
      const startPct = (clip.timeline_start / totalTicks) * 100;
      const widthPct = Math.max(0.8, (clip.duration / totalTicks) * 100);
      const durSec = clip.duration / TICKS_PER_SEC;
      const hasChroma = clip.fx_graph.nodes.some((n) => n.enabled && n.op.toLowerCase().includes("chroma"));
      const asset = assetMap.get(clip.asset_id) ?? null;
      const assetKind = asset ? asset.kind.toLowerCase() : isAudio ? "audio" : "video";
      const isGfx = asset && asset.color_branch.toLowerCase() === "graphics" && (assetKind === "image" || assetKind === "slide_pdf");
      const assetFname = asset ? basenameOf(asset.path) : clip.asset_id;

      const bar = document.createElement("div");
      let kindCls = "";
      if (isAudio) kindCls = "kind-audio";
      else if (hasChroma) kindCls = "kind-keyer";
      else if (isGfx) kindCls = "kind-gfx";

      bar.className = `nle-clip ${kindCls} ${selectedClipId === clip.id ? "selected" : ""}`;
      bar.dataset.clipId = clip.id;
      bar.dataset.trackId = track.id;
      bar.style.left = `${startPct}%`;
      bar.style.width = `${widthPct}%`;
      bar.title = `${clip.id} · ${assetFname}\nStart: ${formatTc(clip.timeline_start)} · Dauer: ${durSec.toFixed(2)}s\nZiehen = Verschieben · Ränder = Trimmen`;

      // Visual background: Real Filmstrip Thumbnails (video/image) OR Real Audio Waveform + Inline Volume Curve!
      if (isAudio) {
        const wfCanvas = document.createElement("canvas");
        wfCanvas.className = "clip-waveform";
        wfCanvas.width = 240;
        wfCanvas.height = 56;
        bar.appendChild(wfCanvas);
        const cachedWf = waveformCache.get(`${clip.asset_id}:160`);
        if (cachedWf) {
          drawWaveformCanvas(wfCanvas, cachedWf);
        } else {
          void loadWaveformPeaks(clip.asset_id, 160).then((peaks) => {
            if (peaks) drawWaveformCanvas(wfCanvas, peaks);
          });
        }
        // Interactive Volume Rubberband Curve + Fade Handles directly inside the audio track!
        attachClipVolumeCurveOverlay(bar, clip, {
          fetchJson,
          refreshState,
          refreshAudioMix: refreshAudioMixNow,
          showHud: (x, y, txt) => showDragHud(x, y, txt),
          hideHud: () => showDragHud(0, 0, null),
          setStatusHint,
          onSelectClip: () => selectClip(clip, track, asset ?? null),
        });
        bar.addEventListener("dblclick", (ev) => {
          if ((ev.target as HTMLElement).closest(".clip-vol-hit, .clip-vol-dot, .clip-fade-handle")) return;
          ev.stopPropagation();
          selectClip(clip, track, asset ?? null);
          audioEditor.open(clip.id);
        });
      } else {
        const strip = document.createElement("div");
        strip.className = "clip-filmstrip";
        const clipPx = (widthPct / 100) * lanesWidthPx;
        const tileCount = assetKind === "video"
          ? Math.max(1, Math.min(8, Math.round(clipPx / 88)))
          : Math.max(1, Math.min(4, Math.ceil(clipPx / 120)));

        for (let i = 0; i < tileCount; i++) {
          const img = document.createElement("img");
          img.className = "clip-thumb-tile";
          img.draggable = false;
          img.alt = clip.id;

          let sampleSourceTick = 0;
          if (assetKind === "video") {
            const frac = tileCount === 1 ? 0.25 : (i + 0.5) / tileCount;
            const rawTick = clip.source_in + Math.round(clip.duration * frac);
            const assetDur = asset ? Math.max(0, asset.duration_ticks - ticksPerFrame()) : rawTick;
            sampleSourceTick = Math.max(0, Math.min(rawTick, assetDur));
          }

          const cached = thumbUrlCache.get(getThumbKey(clip.asset_id, sampleSourceTick, 160, 90));
          if (cached) {
            img.src = cached;
          } else {
            void loadThumbnailUrl(clip.asset_id, sampleSourceTick, 160, 90).then((u) => {
              if (u) img.src = u;
            });
          }
          strip.appendChild(img);
        }
        bar.appendChild(strip);
      }

      // Interactive draggable Transition In / Out ramps directly on video/graphics timeline clips
      if (!isAudio) {
        attachClipTransitionRamps(bar, clip, {
          fetchJson,
          refreshState,
          showHud: (x, y, txt) => showDragHud(x, y, txt),
          hideHud: () => showDragHud(0, 0, null),
          setStatusHint,
          onSelectClip: () => selectClip(clip, track, asset ?? null),
          isBladeMode: () => activeTool === "blade",
        });
      }

      // Visual keyframe diamonds directly on timeline clips
      const kfTicks = collectClipKeyframeTicks(clip);
      if (kfTicks.length > 0) {
        const kfTrackEl = document.createElement("div");
        kfTrackEl.className = "clip-kf-bar";
        for (const kt of kfTicks) {
          const kPct = Math.max(2, Math.min(98, (kt / Math.max(1, clip.duration)) * 100));
          const dia = document.createElement("span");
          dia.className = "clip-kf-diamond";
          dia.style.left = `${kPct}%`;
          dia.title = `Keyframe @ +${(kt / TICKS_PER_SEC).toFixed(2)}s (Klick = Keyframe-Editor)`;
          dia.addEventListener("pointerdown", (ev) => {
            ev.stopPropagation();
            selectClip(clip, track, asset ?? null);
            stopPlayback();
            requestFrame(clip.timeline_start + kt, { draft: false });
            switchRightTab("keyframes");
          });
          kfTrackEl.appendChild(dia);
        }
        bar.appendChild(kfTrackEl);
      }

      // Crisp bottom overlay bar with Clip ID, Asset Filename, Duration & FX/Audio badges
      const overlay = document.createElement("div");
      overlay.className = "clip-overlay-bar";
      overlay.innerHTML = `
        <span class="clip-title">${escapeHtml(clip.id)} · ${escapeHtml(assetFname)}</span>
        <span class="clip-meta-right">
          ${isAudio ? `<button class="clip-audio-edit-btn" title="Im Audio-Editor Popup bearbeiten">♪ Edit</button>` : ""}
          <span class="clip-dur-tag">${durSec.toFixed(1)}s</span>
          ${kfTicks.length > 0 ? `<span class="clip-kf-badge" title="${kfTicks.length} Keyframes">◆${kfTicks.length}</span>` : ""}
          ${hasChroma ? `<span class="clip-fx-badge">KEY</span>` : ""}
        </span>
      `;
      const inlineAeBtn = overlay.querySelector<HTMLButtonElement>(".clip-audio-edit-btn");
      if (inlineAeBtn) {
        inlineAeBtn.addEventListener("pointerdown", (ev) => ev.stopPropagation());
        inlineAeBtn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          selectClip(clip, track, asset ?? null);
          audioEditor.open(clip.id);
        });
      }
      bar.appendChild(overlay);

      // Left & Right Trim Handles
      const handleL = document.createElement("div");
      handleL.className = "clip-handle clip-handle-l";
      handleL.title = "Clip-Anfang trimmen";
      const handleR = document.createElement("div");
      handleR.className = "clip-handle clip-handle-r";
      handleR.title = "Clip-Ende trimmen";
      bar.appendChild(handleL);
      bar.appendChild(handleR);

      // Pointerdown on trim handles or clip body
      handleL.addEventListener("pointerdown", (e) => {
        if (activeTool === "blade") return;
        e.stopPropagation();
        e.preventDefault();
        beginClipDrag("trim-l", clip, track, bar, e);
      });
      handleR.addEventListener("pointerdown", (e) => {
        if (activeTool === "blade") return;
        e.stopPropagation();
        e.preventDefault();
        beginClipDrag("trim-r", clip, track, bar, e);
      });
      bar.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        e.preventDefault();

        // Blade tool: split clip right at click position!
        if (activeTool === "blade") {
          const rect = timelineLanesInner.getBoundingClientRect();
          const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
          const splitTick = snapTickToFrame(Math.round(ratio * totalTicks));
          if (splitTick > clip.timeline_start && splitTick < clip.timeline_start + clip.duration) {
            void splitClipAt(clip.id, splitTick);
          } else {
            setStatusHint("Klicke innerhalb des Clips zum Schneiden");
          }
          return;
        }

        beginClipDrag("move", clip, track, bar, e);
      });

      lane.appendChild(bar);
    }
    lanesFrag.appendChild(lane);
  }

  // Place "+ Video" / "+ Audio" cleanly BELOW the last track row (never covering A1!)
  const footer = document.createElement("div");
  footer.className = "track-headers-footer";
  const fBtnV = document.createElement("button");
  fBtnV.className = "hdr-add-btn video";
  fBtnV.textContent = "+ Video";
  fBtnV.title = "Neue Video-Spur (V) anlegen";
  fBtnV.addEventListener("click", () => void addTrack("video"));
  const fBtnA = document.createElement("button");
  fBtnA.className = "hdr-add-btn audio";
  fBtnA.textContent = "+ Audio";
  fBtnA.title = "Neue Audio-Spur (A) anlegen";
  fBtnA.addEventListener("click", () => void addTrack("audio"));
  footer.appendChild(fBtnV);
  footer.appendChild(fBtnA);
  headersFrag.appendChild(footer);

  timecodeRuler.replaceChildren(rulerFrag);
  trackHeadersList.replaceChildren(headersFrag);
  tracksContainer.replaceChildren(lanesFrag);
  tracksContainer.classList.toggle("blade-mode", activeTool === "blade");
  } finally {
    timelineLanesScroll.scrollTop = savedScrollTop;
    timelineLanesScroll.scrollLeft = savedScrollLeft;
    trackHeadersList.scrollTop = savedScrollTop;
    isRenderingTimeline = false;
  }
}

function beginClipDrag(
  mode: "move" | "trim-l" | "trim-r",
  clip: FullClip,
  track: FullTrack,
  barEl: HTMLElement,
  ev: PointerEvent,
) {
  stopPlayback();
  const lanesWidth = Math.max(1, timelineLanesInner.getBoundingClientRect().width);
  activeDrag = {
    mode,
    clip,
    track,
    barEl,
    pointerId: ev.pointerId,
    startClientX: ev.clientX,
    startClientY: ev.clientY,
    origStart: clip.timeline_start,
    origDur: clip.duration,
    origSourceIn: clip.source_in ?? 0,
    lanesWidth,
    moved: false,
    currentStart: clip.timeline_start,
    currentDur: clip.duration,
    currentSourceIn: clip.source_in ?? 0,
    targetTrackId: track.id,
  };
  try {
    barEl.setPointerCapture(ev.pointerId);
  } catch {
    // ignore if synthetic pointer event
  }
}

function handleClipDragMove(ev: PointerEvent) {
  if (!activeDrag) return;
  const d = activeDrag;
  const dx = ev.clientX - d.startClientX;
  const dy = ev.clientY - d.startClientY;
  if (!d.moved && Math.hypot(dx, dy) < 4) return;

  if (!d.moved) {
    d.moved = true;
    d.barEl.classList.add("dragging");
  }

  const totalTicks = timelineDurationTicks();
  const deltaTicks = Math.round((dx / d.lanesWidth) * totalTicks);
  const minDur = Math.max(ticksPerFrame() * 2, 100 * TICKS_PER_MS);
  const tpf = ticksPerFrame();

  if (d.mode === "move") {
    const rawStart = Math.max(0, Math.round((d.origStart + deltaTicks) / tpf) * tpf);
    const snapped = applyMagneticSnap(rawStart, d.lanesWidth, d.clip.id, d.origDur);
    d.currentStart = snapped.tick;
    showSnapGuide(snapped.snappedAt);
    d.barEl.style.left = `${(d.currentStart / totalTicks) * 100}%`;

    // Detect compatible target track lane under pointer Y
    const srcIsAudio = d.track.kind === "audio";
    let matchedTrackId = d.track.id;
    let matchedTrackName = d.track.name;
    document.querySelectorAll<HTMLElement>(".track-lane").forEach((laneEl) => {
      laneEl.classList.remove("drop-target");
      const r = laneEl.getBoundingClientRect();
      if (ev.clientY >= r.top && ev.clientY <= r.bottom) {
        const laneIsAudio = laneEl.dataset.trackKind === "audio";
        if (laneIsAudio === srcIsAudio && laneEl.dataset.trackId) {
          matchedTrackId = laneEl.dataset.trackId;
          if (matchedTrackId !== d.track.id) {
            laneEl.classList.add("drop-target");
            const foundTr = details?.tracks.find((t) => t.id === matchedTrackId);
            if (foundTr) matchedTrackName = foundTr.name;
          }
        }
      }
    });
    d.targetTrackId = matchedTrackId;

    const deltaSec = (d.currentStart - d.origStart) / TICKS_PER_SEC;
    const sign = deltaSec >= 0 ? "+" : "";
    const trackHint = matchedTrackId !== d.track.id ? ` → ${matchedTrackName}` : "";
    showDragHud(
      ev.clientX,
      ev.clientY,
      `${d.clip.id}  ${formatTc(d.currentStart)} (${sign}${deltaSec.toFixed(2)}s)${trackHint}`,
    );
  } else if (d.mode === "trim-r") {
    const rawEnd = Math.max(d.origStart + minDur, Math.round((d.origStart + d.origDur + deltaTicks) / tpf) * tpf);
    const snapped = applyMagneticSnap(rawEnd, d.lanesWidth, d.clip.id);
    const clampedEnd = Math.max(d.origStart + minDur, snapped.tick);
    d.currentDur = clampedEnd - d.origStart;
    showSnapGuide(snapped.snappedAt);
    d.barEl.style.width = `${Math.max(0.8, (d.currentDur / totalTicks) * 100)}%`;
    showDragHud(
      ev.clientX,
      ev.clientY,
      `Trim Ende · Dauer ${(d.currentDur / TICKS_PER_SEC).toFixed(2)}s (${formatTc(clampedEnd)})`,
    );
  } else if (d.mode === "trim-l") {
    const fixedEnd = d.origStart + d.origDur;
    const maxStart = fixedEnd - minDur;
    const rawStart = Math.max(0, Math.min(maxStart, Math.round((d.origStart + deltaTicks) / tpf) * tpf));
    const snapped = applyMagneticSnap(rawStart, d.lanesWidth, d.clip.id);
    let newStart = Math.max(0, Math.min(maxStart, snapped.tick));
    let shift = newStart - d.origStart;
    // Prevent source_in from going negative
    if (d.origSourceIn + shift < 0) {
      shift = -d.origSourceIn;
      newStart = d.origStart + shift;
    }
    d.currentStart = newStart;
    d.currentDur = fixedEnd - newStart;
    d.currentSourceIn = Math.max(0, d.origSourceIn + shift);
    showSnapGuide(snapped.snappedAt);
    d.barEl.style.left = `${(d.currentStart / totalTicks) * 100}%`;
    d.barEl.style.width = `${Math.max(0.8, (d.currentDur / totalTicks) * 100)}%`;
    showDragHud(
      ev.clientX,
      ev.clientY,
      `Trim Start · ${formatTc(d.currentStart)} · Dauer ${(d.currentDur / TICKS_PER_SEC).toFixed(2)}s`,
    );
  }
}

async function finishClipDrag() {
  if (!activeDrag) return;
  const d = activeDrag;
  activeDrag = null;
  d.barEl.classList.remove("dragging");
  document.querySelectorAll(".track-lane.drop-target").forEach((el) => {
    el.classList.remove("drop-target");
  });
  showSnapGuide(null);
  showDragHud(0, 0, null);

  if (!d.moved) {
    // Plain click -> select clip cleanly
    const asset = details?.assets.find((a) => a.id === d.clip.asset_id) ?? null;
    selectClip(d.clip, d.track, asset);
    return;
  }

  try {
    if (d.mode === "move") {
      const targetTr = d.targetTrackId !== d.track.id ? d.targetTrackId : undefined;
      await fetchJson("/api/timeline/move", {
        method: "POST",
        body: JSON.stringify({
          clip_id: d.clip.id,
          new_timeline_start: d.currentStart,
          target_track_id: targetTr,
        }),
      });
      selectedClipId = d.clip.id;
      setStatusHint(`Clip ${d.clip.id} verschoben → ${formatTc(d.currentStart)}`);
    } else if (d.mode === "trim-r") {
      await fetchJson("/api/timeline/trim", {
        method: "POST",
        body: JSON.stringify({
          clip_id: d.clip.id,
          new_duration: d.currentDur,
        }),
      });
      selectedClipId = d.clip.id;
      setStatusHint(`Clip ${d.clip.id} getrimmt → Dauer ${(d.currentDur / TICKS_PER_SEC).toFixed(2)}s`);
    } else if (d.mode === "trim-l") {
      await fetchJson("/api/timeline/trim", {
        method: "POST",
        body: JSON.stringify({
          clip_id: d.clip.id,
          new_timeline_start: d.currentStart,
          new_duration: d.currentDur,
          new_source_in: d.currentSourceIn,
        }),
      });
      selectedClipId = d.clip.id;
      setStatusHint(`Clip ${d.clip.id} Anfang getrimmt → ${formatTc(d.currentStart)}`);
    }
    await refreshState();
  } catch (err) {
    setStatusHint(`Bearbeitung fehlgeschlagen: ${String(err)}`);
    renderTimeline();
  }
}

async function splitClipAt(clipId: string, splitTick: number) {
  stopPlayback();
  try {
    await fetchJson("/api/timeline/split", {
      method: "POST",
      body: JSON.stringify({ clip_id: clipId, split_at_tick: splitTick }),
    });
    setStatusHint(`Clip ${clipId} geschnitten @ ${formatTc(splitTick)}`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Schnitt fehlgeschlagen: ${String(err)}`);
  }
}

async function deleteSelectedClip() {
  if (!selectedClipId) {
    setStatusHint("Kein Clip zum Löschen ausgewählt");
    return;
  }
  stopPlayback();
  const id = selectedClipId;
  try {
    await fetchJson("/api/timeline/delete", {
      method: "POST",
      body: JSON.stringify({ clip_id: id }),
    });
    selectedClipId = null;
    setStatusHint(`Clip ${id} gelöscht (Ctrl+Z zum Rückgängigmachen)`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Löschen fehlgeschlagen: ${String(err)}`);
  }
}

async function doUndo() {
  stopPlayback();
  try {
    await fetchJson("/api/project/undo", { method: "POST" });
    setStatusHint("Rückgängig ausgeführt");
    await refreshState();
  } catch {
    setStatusHint("Nichts zum Rückgängigmachen");
  }
}

async function doRedo() {
  stopPlayback();
  try {
    await fetchJson("/api/project/redo", { method: "POST" });
    setStatusHint("Wiederholen ausgeführt");
    await refreshState();
  } catch {
    setStatusHint("Nichts zum Wiederholen");
  }
}

function extractVec2(v: unknown, fallback: [number, number]): { val: [number, number]; keyframed: boolean } {
  if (Array.isArray(v) && v.length >= 2) {
    return { val: [Number(v[0]) || 0, Number(v[1]) || 0], keyframed: false };
  }
  if (v && typeof v === "object" && "keyframes" in (v as Record<string, unknown>)) {
    const kfs = (v as { keyframes: Array<{ value: [number, number] }> }).keyframes;
    if (kfs.length > 0 && Array.isArray(kfs[0].value)) {
      return { val: [Number(kfs[0].value[0]) || 0, Number(kfs[0].value[1]) || 0], keyframed: true };
    }
    return { val: fallback, keyframed: true };
  }
  return { val: fallback, keyframed: false };
}

function extractScalar(v: unknown, fallback: number): { val: number; keyframed: boolean } {
  if (typeof v === "number") return { val: v, keyframed: false };
  if (v && typeof v === "object" && "keyframes" in (v as Record<string, unknown>)) {
    const kfs = (v as { keyframes: Array<{ value: number }> }).keyframes;
    if (kfs.length > 0 && typeof kfs[0].value === "number") {
      return { val: kfs[0].value, keyframed: true };
    }
    return { val: fallback, keyframed: true };
  }
  return { val: fallback, keyframed: false };
}

function syncAudioEditorClips() {
  if (!details) {
    audioEditor.syncClips([], null, null);
    return;
  }
  const assetMap = new Map(details.assets.map((a) => [a.id, a]));
  const items: Array<{ clip: FullAudioClipLike; label: string }> = [];
  for (const tr of details.tracks) {
    for (const c of tr.clips) {
      const a = assetMap.get(c.asset_id);
      const isImg = a && a.kind === "image";
      if (isImg) continue;
      const fname = a ? basenameOf(a.path) : c.asset_id;
      const prefix = tr.kind === "audio" ? "♪" : "🎬";
      items.push({
        clip: c as FullAudioClipLike,
        label: `${prefix} ${c.id} · ${fname} (${tr.name})`,
      });
    }
  }
  const musicDuck = details.audio_buses?.music?.sidechain_duck ?? null;
  audioEditor.syncClips(items, selectedClipId, musicDuck);
}

function refreshSelectedClipInspector() {
  const found = findClipAndTrack(selectedClipId);
  const inputs = [inPosX, inPosY, inScaleX, inScaleY, inRot, inOpacity];
  if (!found) {
    activeClipInd.textContent = "Kein Clip gewählt";
    document.getElementById("clip-inspector-empty")!.classList.remove("hidden");
    document.getElementById("clip-inspector-body")!.classList.add("hidden");
    ciTransformNote.classList.add("hidden");
    inputs.forEach((inp) => {
      inp.disabled = true;
    });
    studioV4.syncSelectedClip(null);
    keyframeEditor.syncClip(null, false);
    syncAudioEditorClips();
    captionsStudio.syncAssets(details?.assets ?? [], null);
    deliverSync.syncProjectContext();
    return;
  }
  const { clip, track } = found;
  const asset = details?.assets.find((a) => a.id === clip.asset_id) ?? null;
  populateInspectorForClip(clip, track, asset);
  studioV4.syncSelectedClip(clip);
  keyframeEditor.syncClip(clip, track.kind === "audio");
  syncAudioEditorClips();
  captionsStudio.syncAssets(details?.assets ?? [], clip.asset_id);
  deliverSync.syncProjectContext();
}

function populateInspectorForClip(clip: FullClip, track: FullTrack, asset: AssetRecord | null) {
  activeClipInd.textContent = `CLIP: ${clip.id} (${asset ? basenameOf(asset.path) : clip.asset_id})`;
  document.getElementById("clip-inspector-empty")!.classList.add("hidden");
  document.getElementById("clip-inspector-body")!.classList.remove("hidden");
  document.getElementById("ci-id")!.textContent = clip.id;
  document.getElementById("ci-asset")!.textContent = asset ? basenameOf(asset.path) : clip.asset_id;
  document.getElementById("ci-track")!.textContent = track.name;
  document.getElementById("ci-timing")!.textContent = `${formatTc(clip.timeline_start)} (${(clip.duration / TICKS_PER_SEC).toFixed(2)}s)`;
  document.getElementById("ci-branch")!.textContent = asset ? asset.color_branch.toUpperCase() : "--";
  const fxNames = clip.fx_graph.nodes.filter((n) => n.enabled).map((n) => n.op);
  document.getElementById("ci-fx")!.textContent = fxNames.length > 0 ? fxNames.join(", ") : "None";
  document.getElementById("ci-blend")!.textContent = clip.blend_mode;

  const isAudio = track.kind === "audio";
  const pos = extractVec2(clip.transform.position, [0, 0]);
  const sc = extractVec2(clip.transform.scale, [1, 1]);
  const rot = extractScalar(clip.transform.rotation_deg, 0);
  const opa = extractScalar(clip.transform.opacity, 1);

  inPosX.value = pos.val[0].toFixed(1);
  inPosY.value = pos.val[1].toFixed(1);
  inScaleX.value = sc.val[0].toFixed(3);
  inScaleY.value = sc.val[1].toFixed(3);
  inRot.value = rot.val.toFixed(1);
  inOpacity.value = Math.round(opa.val * 100).toString();

  const inputs = [inPosX, inPosY, inScaleX, inScaleY, inRot, inOpacity];
  inputs.forEach((inp) => {
    inp.disabled = isAudio;
  });
  ciTransformNote.classList.toggle("hidden", !(pos.keyframed || sc.keyframed || rot.keyframed || opa.keyframed));

  // If this clip has chroma keyer params, load them into the Keyer sliders
  const chromaNode = clip.fx_graph.nodes.find((n) => n.enabled && n.op.toLowerCase().includes("chroma"));
  if (chromaNode) {
    const keyVal = `${clip.id}::${clip.asset_id}`;
    for (const opt of Array.from(chromaClipSelect.options)) {
      if (opt.value === keyVal) {
        chromaClipSelect.value = keyVal;
        break;
      }
    }
    if (chromaNode.params) {
      const p = chromaNode.params as Partial<ChromaKeyParams>;
      if (Array.isArray(p.key_color) && p.key_color.length === 3) {
        chromaKeyColor = [Number(p.key_color[0]), Number(p.key_color[1]), Number(p.key_color[2])];
      }
      if (typeof p.clip_black === "number") slClipBlack.value = String(p.clip_black);
      if (typeof p.clip_white === "number") slClipWhite.value = String(p.clip_white);
      if (typeof p.despill_strength === "number") slDespill.value = String(p.despill_strength);
      if (typeof p.choke_px === "number") slChoke.value = String(p.choke_px);
      if (typeof p.light_wrap_intensity === "number") slLightWrap.value = String(p.light_wrap_intensity);
      if (typeof p.soft_shadow_opacity === "number") slShadow.value = String(p.soft_shadow_opacity);
      if (typeof p.use_ibk === "boolean") chromaUseIbk = p.use_ibk;
      updateSliderLabels();
    }
  }
}

function selectClip(clip: FullClip, track: FullTrack, asset: AssetRecord | null) {
  selectedClipId = clip.id;
  populateInspectorForClip(clip, track, asset);
  studioV4.syncSelectedClip(clip);
  keyframeEditor.syncClip(clip, track.kind === "audio");
  syncAudioEditorClips();
  if (track.kind !== "audio") {
    if (Array.from(colorClipSelect.options).some((o) => o.value === clip.id)) {
      colorClipSelect.value = clip.id;
      loadColorGradeFromClip(clip.id);
    }
    const keyVal = `${clip.id}::${clip.asset_id}`;
    if (Array.from(chromaClipSelect.options).some((o) => o.value === keyVal)) {
      chromaClipSelect.value = keyVal;
    }
  }
  renderFxNodeGraph();
  document.querySelectorAll<HTMLElement>(".nle-clip").forEach((el) => {
    el.classList.toggle("selected", el.dataset.clipId === selectedClipId);
  });
}

async function commitTransformInputs() {
  if (!selectedClipId) return;
  try {
    await fetchJson("/api/clip/transform", {
      method: "POST",
      body: JSON.stringify({
        clip_id: selectedClipId,
        pos_x: Number(inPosX.value) || 0,
        pos_y: Number(inPosY.value) || 0,
        scale_x: Number(inScaleX.value) || 1,
        scale_y: Number(inScaleY.value) || 1,
        rotation_deg: Number(inRot.value) || 0,
        opacity: Math.max(0, Math.min(1, (Number(inOpacity.value) || 0) / 100)),
      }),
    });
    setStatusHint(`Transform für ${selectedClipId} aktualisiert`);
    await refreshState();
  } catch (err) {
    setStatusHint(`Transform-Fehler: ${String(err)}`);
  }
}

function updatePlayheadUi(tick: number) {
  const total = timelineDurationTicks();
  const pct = Math.max(0, Math.min(100, (tick / total) * 100));
  timelinePlayhead.style.left = `${pct}%`;
  scrubber.value = String(tickToFrameIndex(tick));
  tcDisplay.textContent = formatTc(tick);
  keyframeEditor.updatePlayhead(tick);
  audioEditor.updatePlayhead(tick);
}

function scrubFromTimelinePointer(clientX: number, draft: boolean) {
  if (!summary) return;
  const rect = timelineLanesInner.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
  const tick = snapTickToFrame(Math.round(ratio * timelineDurationTicks()));
  requestFrame(tick, { draft });
}

function populateChromaClips() {
  if (!details) return;
  const prev = chromaClipSelect.value;
  chromaClipSelect.innerHTML = "";
  let defaultKeyerVal = "";
  for (const track of details.tracks) {
    if (track.kind === "audio") continue;
    for (const clip of track.clips) {
      const opt = document.createElement("option");
      const val = `${clip.id}::${clip.asset_id}`;
      opt.value = val;
      const hasKey = clip.fx_graph.nodes.some((n) => n.enabled && n.op.toLowerCase().includes("chroma"));
      opt.textContent = hasKey ? `★ ${clip.id} (${clip.asset_id})` : `${clip.id} (${clip.asset_id})`;
      chromaClipSelect.appendChild(opt);
      if (hasKey && !defaultKeyerVal) defaultKeyerVal = val;
    }
  }
  if (prev && Array.from(chromaClipSelect.options).some((o) => o.value === prev)) {
    chromaClipSelect.value = prev;
  } else if (defaultKeyerVal) {
    chromaClipSelect.value = defaultKeyerVal;
  }
}

function getSelectedChromaTarget(): { clipId: string; assetId: string } | null {
  const val = chromaClipSelect.value;
  if (!val?.includes("::")) return null;
  const [clipId, assetId] = val.split("::");
  return { clipId, assetId };
}

function currentChromaParams(): ChromaKeyParams {
  return {
    key_color: chromaKeyColor,
    clip_black: Number(slClipBlack.value),
    clip_white: Number(slClipWhite.value),
    despill_strength: Number(slDespill.value),
    choke_px: Number(slChoke.value),
    light_wrap_intensity: Number(slLightWrap.value),
    soft_shadow_opacity: Number(slShadow.value),
    use_ibk: chromaUseIbk,
  };
}

function updateSliderLabels() {
  document.getElementById("val-clip-black")!.textContent = Number(slClipBlack.value).toFixed(2);
  document.getElementById("val-clip-white")!.textContent = Number(slClipWhite.value).toFixed(2);
  document.getElementById("val-despill")!.textContent = Number(slDespill.value).toFixed(2);
  document.getElementById("val-choke")!.textContent = Number(slChoke.value).toFixed(1);
  document.getElementById("val-lightwrap")!.textContent = Number(slLightWrap.value).toFixed(2);
  document.getElementById("val-shadow")!.textContent = Number(slShadow.value).toFixed(2);
}

function setChromaLive(enabled: boolean, viewMode?: string) {
  chromaActiveToggle.checked = enabled;
  if (viewMode) {
    chromaViewMode = viewMode;
    document.querySelectorAll<HTMLButtonElement>(".vm-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.vm === viewMode);
    });
  }
  viewerModeBadge.textContent = enabled ? `KEYER · ${chromaViewMode.toUpperCase()}` : "TIMELINE";
  viewerModeBadge.classList.toggle("chroma-live", enabled);

  document.querySelectorAll<HTMLButtonElement>(".qvm-btn").forEach((b) => {
    const target = b.dataset.qvm!;
    const active = enabled ? target === chromaViewMode : target === "timeline";
    b.classList.toggle("active", active);
  });
  requestFrame(currentTick, { draft: false });
}

async function requestChromaPreview() {
  const target = getSelectedChromaTarget();
  if (!target) return;
  if (chromaPreviewInFlight) {
    chromaPreviewDirty = true;
    return;
  }
  chromaPreviewInFlight = true;
  chromaPreviewDirty = false;
  lastRequestStart = performance.now();
  try {
    const res = await fetch("/api/chroma/preview", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-AetherCut-Token": sessionToken,
      },
      body: JSON.stringify({
        fg_asset_id: target.assetId,
        tick: currentTick,
        params: currentChromaParams(),
        view_mode: chromaViewMode,
      }),
    });
    if (res.ok) {
      const mHeader = res.headers.get("X-AetherCut-Chroma-Metrics");
      if (mHeader) {
        const m = JSON.parse(mHeader) as ChromaMetrics;
        const setMetric = (id: string, text: string, status: "ok" | "warn" | "err") => {
          const el = document.getElementById(id)!;
          el.textContent = text;
          el.className = `tele-val ${status}`;
        };
        setMetric("m-bg-noise", `${m.bg_residual_alpha_pct.toFixed(2)}%`, m.bg_residual_alpha_pct < 0.5 ? "ok" : "err");
        setMetric("m-fg-holes", `${m.fg_core_hole_pct.toFixed(2)}%`, m.fg_core_hole_pct < 0.1 ? "ok" : "err");
        setMetric("m-edge-spill", m.edge_spill_score.toFixed(3), m.edge_spill_score < 0.15 ? "ok" : "warn");
        setMetric("m-fg-cov", `${m.fg_coverage_pct.toFixed(1)}%`, "ok");
      }
      const qoiBytes = new Uint8Array(await res.arrayBuffer());
      drawQoiToCanvas(qoiBytes);
      latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
    }
  } finally {
    chromaPreviewInFlight = false;
    if (chromaPreviewDirty) void requestChromaPreview();
  }
}

async function commitChromaParams() {
  const target = getSelectedChromaTarget();
  if (!target) return;
  chromaCommitStatus.textContent = "Schreibe atomaren OCC-Patch…";
  try {
    await fetchJson("/api/chroma/commit", {
      method: "POST",
      body: JSON.stringify({
        clip_id: target.clipId,
        params: currentChromaParams(),
      }),
    });
    chromaCommitStatus.textContent = `Gespeichert für ${target.clipId} (1 atomarer Patch)`;
    await refreshState();
  } catch (err) {
    chromaCommitStatus.textContent = `Fehler: ${String(err)}`;
  }
}

// ============================================================================
// STUDIO UI v3: FUSION FX NODE-GRAPH, 3-WAY COLOR WHEELS & DELIVER EXPORT
// ============================================================================

function resolveActiveFxClip(): FullClip | null {
  if (!details) return null;
  if (selectedClipId) {
    const f = findClipAndTrack(selectedClipId);
    if (f && f.track.kind !== "audio") return f.clip;
  }
  const chTarget = getSelectedChromaTarget();
  if (chTarget) {
    const f = findClipAndTrack(chTarget.clipId);
    if (f) return f.clip;
  }
  if (colorClipSelect.value) {
    const f = findClipAndTrack(colorClipSelect.value);
    if (f) return f.clip;
  }
  for (const tr of details.tracks) {
    if (tr.kind !== "audio" && tr.clips.length > 0) return tr.clips[0];
  }
  return null;
}

function renderFxNodeGraph() {
  fxNodeGraphEl.innerHTML = "";
  const clip = resolveActiveFxClip();
  if (!clip) {
    fxNodeGraphEl.innerHTML = `<span class="empty-hint">Kein Video-Clip für FX Node-Graph vorhanden.</span>`;
    return;
  }

  const mkIo = (lbl: string) => {
    const el = document.createElement("div");
    el.className = "dag-node io";
    el.textContent = lbl;
    return el;
  };
  const mkArrow = () => {
    const ar = document.createElement("span");
    ar.className = "dag-arrow";
    ar.textContent = "→";
    return ar;
  };

  fxNodeGraphEl.appendChild(mkIo(`In:${clip.id}`));

  for (const node of clip.fx_graph.nodes) {
    fxNodeGraphEl.appendChild(mkArrow());
    const opLow = node.op.toLowerCase();
    const isKeyer = opLow.includes("chroma");
    const isColor = opLow.includes("color");
    const el = document.createElement("div");
    el.className = `dag-node ${isKeyer ? "fx-keyer" : isColor ? "fx-color" : ""} ${node.enabled ? "" : "bypassed"}`;
    el.title = `${node.id} (${node.op}) — Klick zum Bearbeiten, LED = Bypass`;

    const led = document.createElement("button");
    led.className = "dag-led";
    led.title = node.enabled ? "Node deaktivieren (Bypass)" : "Node aktivieren";
    led.addEventListener("click", async (e) => {
      e.stopPropagation();
      stopPlayback();
      try {
        await fetchJson("/api/fx/toggle", {
          method: "POST",
          body: JSON.stringify({ clip_id: clip.id, node_id: node.id, enabled: !node.enabled }),
        });
        setStatusHint(`FX Node ${node.id}: ${!node.enabled ? "Aktiv" : "Bypass"}`);
        await refreshState();
      } catch (err) {
        setStatusHint(`FX-Toggle-Fehler: ${String(err)}`);
      }
    });

    const lbl = document.createElement("span");
    lbl.textContent = isKeyer ? "ChromaKey" : isColor ? "ColorGrade" : node.op;

    const del = document.createElement("button");
    del.className = "dag-del";
    del.textContent = "×";
    del.title = `Node „${node.id}“ entfernen`;
    del.addEventListener("click", async (e) => {
      e.stopPropagation();
      stopPlayback();
      try {
        await fetchJson("/api/fx/remove", {
          method: "POST",
          body: JSON.stringify({ clip_id: clip.id, node_id: node.id }),
        });
        setStatusHint(`FX Node ${node.id} entfernt (Ctrl+Z zum Rückgängigmachen)`);
        await refreshState();
      } catch (err) {
        setStatusHint(`FX-Entfernen-Fehler: ${String(err)}`);
      }
    });

    el.addEventListener("click", () => {
      if (isColor) {
        colorClipSelect.value = clip.id;
        loadColorGradeFromClip(clip.id);
        setChromaLive(false);
        switchRightTab("scopes");
      } else if (isKeyer) {
        chromaClipSelect.value = `${clip.id}::${clip.asset_id}`;
        switchRightTab("chroma");
      }
    });

    el.appendChild(led);
    el.appendChild(lbl);
    el.appendChild(del);
    fxNodeGraphEl.appendChild(el);
  }

  fxNodeGraphEl.appendChild(mkArrow());
  fxNodeGraphEl.appendChild(mkIo("Out"));
}

function populateColorClips() {
  if (!details) return;
  const prev = colorClipSelect.value;
  colorClipSelect.innerHTML = "";
  let defaultId = "";
  for (const track of details.tracks) {
    if (track.kind === "audio") continue;
    for (const clip of track.clips) {
      const opt = document.createElement("option");
      opt.value = clip.id;
      const hasGrade = clip.fx_graph.nodes.some((n) => n.enabled && n.op.toLowerCase().includes("color"));
      const asset = details.assets.find((a) => a.id === clip.asset_id);
      const isCam = asset?.color_branch.toLowerCase() === "camera";
      opt.textContent = `${hasGrade ? "● " : ""}${clip.id} (${asset ? basenameOf(asset.path) : clip.asset_id})`;
      colorClipSelect.appendChild(opt);
      if (hasGrade && !defaultId) defaultId = clip.id;
      else if (isCam && !defaultId) defaultId = clip.id;
    }
  }
  if (prev && Array.from(colorClipSelect.options).some((o) => o.value === prev)) {
    colorClipSelect.value = prev;
  } else if (selectedClipId && Array.from(colorClipSelect.options).some((o) => o.value === selectedClipId)) {
    colorClipSelect.value = selectedClipId;
  } else if (defaultId) {
    colorClipSelect.value = defaultId;
  }
  if (colorClipSelect.value) {
    loadColorGradeFromClip(colorClipSelect.value);
  } else {
    drawAllColorWheels();
  }
}

function wheelDiskToRgb(dx: number, dy: number, y: number, chromaScale: number, minVal: number, maxVal: number): [number, number, number] {
  const r = Math.min(1, Math.hypot(dx, dy));
  const theta = Math.atan2(-dy, dx);
  const dR = r * Math.cos(theta) * chromaScale;
  const dG = r * Math.cos(theta - (2 * Math.PI) / 3) * chromaScale;
  const dB = r * Math.cos(theta - (4 * Math.PI) / 3) * chromaScale;
  const clamp = (v: number) => Math.max(minVal, Math.min(maxVal, v));
  return [clamp(y + dR), clamp(y + dG), clamp(y + dB)];
}

function rgbToWheelDisk(rgb: [number, number, number], chromaScale: number): { dx: number; dy: number; y: number } {
  const y = (rgb[0] + rgb[1] + rgb[2]) / 3;
  const r0 = rgb[0] - y;
  const g0 = rgb[1] - y;
  const b0 = rgb[2] - y;
  let dx = ((2 / 3) * (r0 - 0.5 * g0 - 0.5 * b0)) / chromaScale;
  let dy = -((g0 - b0) / Math.sqrt(3)) / chromaScale;
  const mag = Math.hypot(dx, dy);
  if (mag > 1) {
    dx /= mag;
    dy /= mag;
  }
  return { dx, dy, y };
}

function currentColorGradeParams(): ColorGradeParams {
  return {
    exposure_ev: Number(slCgExp.value),
    contrast: Number(slCgCon.value),
    pivot: 0.18,
    saturation: Number(slCgSat.value),
    temperature: Number(slCgTemp.value),
    tint: Number(slCgTint.value),
    lift: wheelDiskToRgb(wheelState.lift.dx, wheelState.lift.dy, wheelState.lift.y, 0.25, -0.5, 0.5),
    gamma: wheelDiskToRgb(wheelState.gamma.dx, wheelState.gamma.dy, wheelState.gamma.y, 0.45, 0.2, 2.5),
    gain: wheelDiskToRgb(wheelState.gain.dx, wheelState.gain.dy, wheelState.gain.y, 0.65, 0.2, 2.5),
  };
}

function updateColorGradeReadouts() {
  const p = currentColorGradeParams();
  document.getElementById("val-cg-exp")!.textContent = p.exposure_ev.toFixed(2);
  document.getElementById("val-cg-con")!.textContent = p.contrast.toFixed(2);
  document.getElementById("val-cg-sat")!.textContent = p.saturation.toFixed(2);
  document.getElementById("val-cg-temp")!.textContent = p.temperature.toFixed(2);
  document.getElementById("val-cg-tint")!.textContent = p.tint.toFixed(2);
  const fmt3 = (v: [number, number, number]) => `${v[0].toFixed(2)}·${v[1].toFixed(2)}·${v[2].toFixed(2)}`;
  readLiftEl.textContent = fmt3(p.lift);
  readGammaEl.textContent = fmt3(p.gamma);
  readGainEl.textContent = fmt3(p.gain);
}

function drawSingleColorWheel(c: HTMLCanvasElement, dx: number, dy: number) {
  const g = c.getContext("2d");
  if (!g) return;
  const w = c.width;
  const h = c.height;
  const cx = w / 2;
  const cy = h / 2;
  const rad = Math.min(cx, cy) - 5;

  g.clearRect(0, 0, w, h);

  // Dark inner well
  g.beginPath();
  g.arc(cx, cy, rad, 0, Math.PI * 2);
  g.fillStyle = "#0a0c10";
  g.fill();

  // Spectrum hue ring matching exact wheelDiskToRgb orientation (0=Red, 120=Green, 240=Blue)
  const steps = 60;
  for (let i = 0; i < steps; i++) {
    const a0 = (i / steps) * Math.PI * 2;
    const a1 = ((i + 1.2) / steps) * Math.PI * 2;
    const hueDeg = ((a0 * 180) / Math.PI + 360) % 360;
    g.beginPath();
    // Canvas Y goes down, our theta = atan2(-dy, dx) goes CCW -> negate angle on canvas
    g.arc(cx, cy, rad - 2, -a1, -a0);
    g.strokeStyle = `hsl(${hueDeg}, 78%, 52%)`;
    g.lineWidth = 4;
    g.stroke();
  }

  // Subtle radial color glow inside disk
  const innerRad = rad - 6;
  const radial = g.createRadialGradient(cx, cy, 2, cx, cy, innerRad);
  radial.addColorStop(0, "rgba(255,255,255,0.03)");
  radial.addColorStop(1, "rgba(255,255,255,0.09)");
  g.beginPath();
  g.arc(cx, cy, innerRad, 0, Math.PI * 2);
  g.fillStyle = radial;
  g.fill();

  // Crosshair reticle
  g.strokeStyle = "rgba(148, 163, 184, 0.22)";
  g.lineWidth = 1;
  g.beginPath();
  g.moveTo(cx - innerRad, cy);
  g.lineTo(cx + innerRad, cy);
  g.moveTo(cx, cy - innerRad);
  g.lineTo(cx, cy + innerRad);
  g.stroke();

  // Offset line + draggable puck
  const px = cx + dx * (innerRad - 3);
  const py = cy + dy * (innerRad - 3);
  if (Math.hypot(dx, dy) > 0.02) {
    g.strokeStyle = "rgba(217, 155, 56, 0.7)";
    g.lineWidth = 1.2;
    g.beginPath();
    g.moveTo(cx, cy);
    g.lineTo(px, py);
    g.stroke();
  }
  g.beginPath();
  g.arc(px, py, 4.5, 0, Math.PI * 2);
  g.fillStyle = "#f8fafc";
  g.fill();
  g.strokeStyle = "#e0483e";
  g.lineWidth = 1.8;
  g.stroke();
}

function drawAllColorWheels() {
  drawSingleColorWheel(wheelLiftCanvas, wheelState.lift.dx, wheelState.lift.dy);
  drawSingleColorWheel(wheelGammaCanvas, wheelState.gamma.dx, wheelState.gamma.dy);
  drawSingleColorWheel(wheelGainCanvas, wheelState.gain.dx, wheelState.gain.dy);
  updateColorGradeReadouts();
}

function loadColorGradeFromClip(clipId: string) {
  const found = findClipAndTrack(clipId);
  const gradeNode = found?.clip.fx_graph.nodes.find((n) => n.op.toLowerCase().includes("color"));
  const p = (gradeNode?.params ?? {}) as Partial<ColorGradeParams>;

  slCgExp.value = String(typeof p.exposure_ev === "number" ? p.exposure_ev : 0);
  slCgCon.value = String(typeof p.contrast === "number" ? p.contrast : 1);
  slCgSat.value = String(typeof p.saturation === "number" ? p.saturation : 1);
  slCgTemp.value = String(typeof p.temperature === "number" ? p.temperature : 0);
  slCgTint.value = String(typeof p.tint === "number" ? p.tint : 0);

  const lift = Array.isArray(p.lift) && p.lift.length === 3 ? (p.lift as [number, number, number]) : ([0, 0, 0] as [number, number, number]);
  const gamma = Array.isArray(p.gamma) && p.gamma.length === 3 ? (p.gamma as [number, number, number]) : ([1, 1, 1] as [number, number, number]);
  const gain = Array.isArray(p.gain) && p.gain.length === 3 ? (p.gain as [number, number, number]) : ([1, 1, 1] as [number, number, number]);

  wheelState.lift = rgbToWheelDisk(lift, 0.25);
  wheelState.gamma = rgbToWheelDisk(gamma, 0.45);
  wheelState.gain = rgbToWheelDisk(gain, 0.65);
  slLiftY.value = String(wheelState.lift.y);
  slGammaY.value = String(wheelState.gamma.y);
  slGainY.value = String(wheelState.gain.y);
  drawAllColorWheels();
}

function applyScopesReportToUi(sc: ColorScopesReport) {
  document.getElementById("sc-avg-ire")!.textContent = `${sc.avg_luma_ire.toFixed(1)} IRE`;
  document.getElementById("sc-clip-hi")!.textContent = `${sc.clipped_highlights_pct.toFixed(1)} %`;
  document.getElementById("sc-crush-blk")!.textContent = `${sc.crushed_blacks_pct.toFixed(1)} %`;
  document.getElementById("sc-rgb-mean")!.textContent = `${Math.round(sc.mean_rgb[0] * 255)}/${Math.round(sc.mean_rgb[1] * 255)}/${Math.round(sc.mean_rgb[2] * 255)}`;
  drawLumaHistogram(sc.luma_histogram_16);
  drawRgbParade(sc.mean_rgb);
}

async function requestColorPreview() {
  const clipId = colorClipSelect.value;
  if (!clipId) return;
  if (colorPreviewInFlight) {
    colorPreviewDirty = true;
    return;
  }
  colorPreviewInFlight = true;
  colorPreviewDirty = false;
  lastRequestStart = performance.now();
  try {
    const res = await fetch("/api/color/preview", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-AetherCut-Token": sessionToken,
      },
      body: JSON.stringify({
        tick: currentTick,
        clip_id: clipId,
        params: currentColorGradeParams(),
        max_w: 960,
      }),
    });
    if (res.ok) {
      const scHdr = res.headers.get("X-AetherCut-Scopes");
      if (scHdr) {
        try {
          applyScopesReportToUi(JSON.parse(scHdr) as ColorScopesReport);
        } catch {
          // ignore
        }
      }
      const qoiBytes = new Uint8Array(await res.arrayBuffer());
      drawQoiToCanvas(qoiBytes);
      latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
    }
  } finally {
    colorPreviewInFlight = false;
    if (colorPreviewDirty) void requestColorPreview();
  }
}

async function commitColorGrade() {
  const clipId = colorClipSelect.value;
  if (!clipId) return;
  colorCommitStatus.textContent = "Schreibe atomaren Color-Grade OCC-Patch…";
  try {
    await fetchJson("/api/color/commit", {
      method: "POST",
      body: JSON.stringify({
        clip_id: clipId,
        params: currentColorGradeParams(),
      }),
    });
    colorCommitStatus.textContent = `Color Grade gespeichert für ${clipId} (1 atomarer Patch)`;
    await refreshState();
  } catch (err) {
    colorCommitStatus.textContent = `Fehler: ${String(err)}`;
  }
}

function bindColorWheel(
  c: HTMLCanvasElement,
  key: "lift" | "gamma" | "gain",
  ySlider: HTMLInputElement,
  neutralY: number,
) {
  let dragging = false;
  const updateFromPointer = (ev: PointerEvent) => {
    const rect = c.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    const rad = Math.max(10, Math.min(rect.width, rect.height) / 2 - 11);
    let dx = (ev.clientX - cx) / rad;
    let dy = (ev.clientY - cy) / rad;
    const mag = Math.hypot(dx, dy);
    if (mag > 1) {
      dx /= mag;
      dy /= mag;
    }
    wheelState[key].dx = dx;
    wheelState[key].dy = dy;
    drawAllColorWheels();
    void requestColorPreview();
  };

  c.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    stopPlayback();
    dragging = true;
    try {
      c.setPointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    updateFromPointer(e);
  });
  c.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    updateFromPointer(e);
  });
  const endWheelDrag = (e: PointerEvent, commit: boolean) => {
    if (!dragging) return;
    dragging = false;
    try {
      c.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    if (commit) void commitColorGrade();
  };
  c.addEventListener("pointerup", (e) => endWheelDrag(e, true));
  c.addEventListener("pointercancel", (e) => endWheelDrag(e, false));
  c.addEventListener("dblclick", () => {
    wheelState[key] = { dx: 0, dy: 0, y: neutralY };
    ySlider.value = String(neutralY);
    drawAllColorWheels();
    void requestColorPreview();
    void commitColorGrade();
  });

  ySlider.addEventListener("input", () => {
    wheelState[key].y = Number(ySlider.value);
    updateColorGradeReadouts();
    void requestColorPreview();
  });
  ySlider.addEventListener("change", () => void commitColorGrade());
  ySlider.addEventListener("dblclick", () => {
    wheelState[key].y = neutralY;
    ySlider.value = String(neutralY);
    updateColorGradeReadouts();
    void requestColorPreview();
    void commitColorGrade();
  });
}

// Deliver / Async MP4 Export helpers
function stopExportPolling() {
  if (exportPollTimer !== null) {
    window.clearInterval(exportPollTimer);
    exportPollTimer = null;
  }
}

function updateExportUi(info: ExportJobInfo) {
  const total = Math.max(1, info.total_frames);
  const pct = Math.min(100, Math.round((info.progress_frames / total) * 100));
  expProgressFill.style.width = `${pct}%`;
  expFramesTxt.textContent = `${info.progress_frames} / ${info.total_frames} Frames`;
  expPctTxt.textContent = `${pct}%`;
  const sec = (info.elapsed_ms / 1000).toFixed(1);

  if (info.state === "working") {
    expStateBadge.textContent = "RENDERT…";
    expStateBadge.style.color = "var(--resolve-gold)";
    expDetailLog.textContent = `GPU Compositing + Rec.709 H.264 Encoding läuft (${sec}s)…`;
    btnExportStart.disabled = true;
    btnExportCancel.classList.remove("hidden");
    btnExportDownload.classList.add("hidden");
  } else if (info.state === "completed") {
    stopExportPolling();
    activeExportJobId = null;
    completedExportJobId = info.job_id;
    completedExportFilename = basenameOf(info.output_path);
    expStateBadge.textContent = "FERTIG";
    expStateBadge.style.color = "var(--ok)";
    const enc = info.encoders ? `${info.encoders.video_encoder} + ${info.encoders.audio_encoder}` : "MP4";
    const peak = info.audio_report ? ` · Peak ${info.audio_report.peak_dbfs.toFixed(1)} dBFS` : "";
    expDetailLog.textContent = `Export abgeschlossen in ${sec}s (${enc}${peak}) → ${info.output_path}`;
    btnExportStart.disabled = false;
    btnExportCancel.classList.add("hidden");
    btnExportDownload.classList.remove("hidden");
    setStatusHint(`MP4-Export fertig: ${completedExportFilename} (${sec}s)`);
  } else if (info.state === "cancelled") {
    stopExportPolling();
    activeExportJobId = null;
    expStateBadge.textContent = "ABGEBROCHEN";
    expStateBadge.style.color = "var(--warn)";
    expDetailLog.textContent = `Export nach ${sec}s abgebrochen.`;
    btnExportStart.disabled = false;
    btnExportCancel.classList.add("hidden");
  } else {
    stopExportPolling();
    activeExportJobId = null;
    expStateBadge.textContent = "FEHLER";
    expStateBadge.style.color = "var(--err)";
    expDetailLog.textContent = `Export fehlgeschlagen: ${info.error ?? "Unbekannter Fehler"}`;
    btnExportStart.disabled = false;
    btnExportCancel.classList.add("hidden");
  }
}

async function startMp4Export() {
  stopPlayback();
  btnExportStart.disabled = true;
  btnExportDownload.classList.add("hidden");
  expStateBadge.textContent = "STARTET…";
  try {
    const exportPayload = deliverSync.getExportStartPayload(
      expFilenameIn.value.trim() || "aethercut_export.mp4",
      Number(expBitrateSel.value) || 8,
      Number(expAudioBitrateSel.value) || 192,
    );
    const info = await fetchJson<ExportJobInfo>("/api/export/start", {
      method: "POST",
      body: JSON.stringify(exportPayload),
    });
    activeExportJobId = info.job_id;
    updateExportUi(info);
    stopExportPolling();
    exportPollTimer = window.setInterval(async () => {
      if (!activeExportJobId) {
        stopExportPolling();
        return;
      }
      try {
        const st = await fetchJson<ExportJobInfo>(`/api/export/status/${activeExportJobId}`);
        updateExportUi(st);
      } catch {
        // ignore transient poll error
      }
    }, 250);
  } catch (err) {
    btnExportStart.disabled = false;
    expStateBadge.textContent = "FEHLER";
    expDetailLog.textContent = `Start fehlgeschlagen: ${String(err)}`;
  }
}

// LIVE COLOR SCOPES RENDERER (DaVinci Resolve Style)
async function refreshScopes() {
  try {
    const sc = await fetchJson<ColorScopesReport>(`/api/scopes?tick=${currentTick}`);
    applyScopesReportToUi(sc);
  } catch {
    // ignore transient error
  }
}

function drawLumaHistogram(bins: number[]) {
  const c = scopeHistCanvas;
  const g = c.getContext("2d")!;
  const w = c.width;
  const h = c.height;
  g.fillStyle = "#07080a";
  g.fillRect(0, 0, w, h);

  g.strokeStyle = "rgba(138, 144, 158, 0.18)";
  g.lineWidth = 1;
  for (let i = 1; i <= 3; i++) {
    const y = Math.round((h * i) / 4) + 0.5;
    g.beginPath();
    g.moveTo(0, y);
    g.lineTo(w, y);
    g.stroke();
  }

  const maxV = Math.max(1, ...bins);
  const bw = w / bins.length;
  for (let i = 0; i < bins.length; i++) {
    const norm = Math.sqrt(bins[i] / maxV);
    const bh = norm * (h - 14);
    const grad = g.createLinearGradient(0, h - bh, 0, h);
    grad.addColorStop(0, "#7dd3fc");
    grad.addColorStop(1, "rgba(59, 130, 246, 0.25)");
    g.fillStyle = grad;
    g.fillRect(i * bw + 2, h - bh, bw - 4, bh);
  }
}

function drawRgbParade(rgb: [number, number, number]) {
  const c = scopeRgbCanvas;
  const g = c.getContext("2d")!;
  const w = c.width;
  const h = c.height;
  g.fillStyle = "#07080a";
  g.fillRect(0, 0, w, h);

  const cols: Array<[string, string, number]> = [
    ["R", "#ef4444", rgb[0]],
    ["G", "#22c55e", rgb[1]],
    ["B", "#3b82f6", rgb[2]],
  ];
  const slot = w / 3;
  cols.forEach(([lbl, col, val], idx) => {
    const bh = Math.max(3, val * (h - 22));
    const x = idx * slot + 16;
    const bw = slot - 32;
    g.fillStyle = col;
    g.globalAlpha = 0.85;
    g.fillRect(x, h - 16 - bh, bw, bh);
    g.globalAlpha = 1.0;
    g.fillStyle = "#94a3b8";
    g.font = "10px monospace";
    g.fillText(`${lbl} ${(val * 100).toFixed(0)}%`, x + 4, h - 4);
  });
}

async function runLinter() {
  try {
    const report = await fetchJson<LintReport>("/api/lint");
    lintCountEl.textContent = String(report.issues.length);
    lintSummaryEl.className = `qc-banner ${report.passed ? "pass" : "fail"}`;
    lintSummaryEl.innerHTML = `
      <span>QC: ${report.passed ? "PASS" : "BLOCKED"}</span>
      <span>ERR ${report.error_count} · WARN ${report.warning_count}</span>
    `;
    expQcPill.className = `exp-qc-pill ${report.passed ? "pass" : "fail"}`;
    expQcPill.textContent = report.passed
      ? `QC: PASS (${report.warning_count} W)`
      : `QC: ${report.error_count} ERR`;
    lintListEl.innerHTML = "";
    if (report.issues.length === 0) {
      lintListEl.innerHTML = `<div class="empty-hint">Keine technischen Fehler oder Warnungen erkannt.</div>`;
    }
    for (const iss of report.issues) {
      const card = document.createElement("div");
      card.className = `studio-card sev-${iss.severity}`;
      const tc = iss.tick !== null ? formatTc(iss.tick) : "PROJEKT";
      card.innerHTML = `
        <div class="card-hdr"><span>${escapeHtml(iss.code)}</span><span>${escapeHtml(tc)}</span></div>
        <div>${escapeHtml(iss.message)}</div>
        ${iss.suggested_fix_tool ? `<div class="micro-status" style="margin-top:4px">MCP Tool: ${escapeHtml(iss.suggested_fix_tool)}</div>` : ""}
      `;
      if (iss.tick !== null) {
        card.addEventListener("click", () => {
          stopPlayback();
          requestFrame(iss.tick!, { draft: false });
        });
      }
      lintListEl.appendChild(card);
    }
  } catch {
    lintSummaryEl.textContent = "QC nicht verfügbar";
  }
}

function sendWsSeek(tick: number, draft: boolean) {
  if (!ws || !wsReady || ws.readyState !== WebSocket.OPEN) return;
  if (wsInFlight) {
    wsPending = { tick, draft };
    return;
  }
  wsInFlight = true;
  wsPending = null;
  lastRequestStart = performance.now();
  const payload: Record<string, unknown> = { type: "seek", tick };
  if (draft && scrubPreviewWidth < 1920) payload.max_w = scrubPreviewWidth;
  ws.send(JSON.stringify(payload));
}

function connectWebSocket() {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws`);
  ws.binaryType = "arraybuffer";

  ws.onopen = () => {
    ws!.send(JSON.stringify({ type: "auth", token: sessionToken }));
  };

  ws.onmessage = (ev) => {
    if (typeof ev.data === "string") {
      try {
        const msg = JSON.parse(ev.data) as { type?: string };
        if (msg.type === "auth_ok") {
          wsReady = true;
          wsInFlight = false;
          wsPending = null;
          wsStatus.className = "status-chip ws-ok";
          wsStatusTxt.textContent = "GPU LIVE";
          requestFrame(currentTick, { draft: false });
        } else if (msg.type === "project_updated") {
          void refreshState();
        }
      } catch {
        // Ignore malformed WS text frames
      }
      return;
    }

    wsInFlight = false;
    if (!chromaActiveToggle.checked) {
      const buf = ev.data as ArrayBuffer;
      if (buf.byteLength >= 20) {
        drawQoiToCanvas(new Uint8Array(buf, 20));
        latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
        renderPinsForTick(currentTick);
      }
    }

    // Immediately flush latest pending seek (zero backlog, always in sync!)
    if (wsPending && !chromaActiveToggle.checked) {
      const next = wsPending;
      wsPending = null;
      sendWsSeek(next.tick, next.draft);
    }
  };

  ws.onclose = () => {
    wsReady = false;
    wsInFlight = false;
    wsPending = null;
    wsStatus.className = "status-chip ws-warn";
    wsStatusTxt.textContent = "OFFLINE";
    window.setTimeout(() => {
      if (!wsReady && sessionToken) connectWebSocket();
    }, 1500);
  };
}

function requestFrame(tick: number, opts?: { draft?: boolean }) {
  const draft = opts?.draft ?? false;
  currentTick = snapTickToFrame(tick);
  updatePlayheadUi(currentTick);

  if (settleTimer !== null) {
    window.clearTimeout(settleTimer);
    settleTimer = null;
  }

  if (chromaActiveToggle.checked) {
    void requestChromaPreview();
  } else if (ws && wsReady && ws.readyState === WebSocket.OPEN) {
    sendWsSeek(currentTick, draft);
    if (draft && !playing) {
      const settleTick = currentTick;
      settleTimer = window.setTimeout(() => {
        if (!playing && currentTick === settleTick && !chromaActiveToggle.checked) {
          sendWsSeek(settleTick, false);
        }
      }, 140);
    }
  } else {
    void fetchFrameHttp(currentTick, draft);
  }

  if (activeRightTab === "scopes") {
    if (scopeTimer !== null) window.clearTimeout(scopeTimer);
    scopeTimer = window.setTimeout(() => void refreshScopes(), 150);
  }
}

async function fetchFrameHttp(tick: number, draft = false) {
  if (httpInFlight) {
    httpPending = { tick, draft };
    return;
  }
  httpInFlight = true;
  httpPending = null;
  lastRequestStart = performance.now();
  try {
    const q =
      draft && scrubPreviewWidth < 1920
        ? `/api/frame?tick=${tick}&max_w=${scrubPreviewWidth}`
        : `/api/frame?tick=${tick}`;
    const res = await fetch(q, {
      headers: { "X-AetherCut-Token": sessionToken },
    });
    if (res.ok && !chromaActiveToggle.checked) {
      drawQoiToCanvas(new Uint8Array(await res.arrayBuffer()));
      latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
      renderPinsForTick(currentTick);
    }
  } finally {
    httpInFlight = false;
    const next = httpPending as { tick: number; draft: boolean } | null;
    if (next) {
      httpPending = null;
      void fetchFrameHttp(next.tick, next.draft);
    }
  }
}

function renderPinsForTick(tick: number) {
  pinLayer.innerHTML = "";
  const tol = ticksPerFrame() * 4;
  comments.forEach((c, idx) => {
    if (Math.abs(c.tick - tick) <= tol) {
      const pin = document.createElement("div");
      pin.className = `pin ${c.resolved ? "resolved" : ""}`;
      pin.style.left = `${c.x_norm * 100}%`;
      pin.style.top = `${c.y_norm * 100}%`;
      pin.textContent = String(idx + 1);
      pin.title = c.text;
      pinLayer.appendChild(pin);
    }
  });
}

function renderComments() {
  commentsList.innerHTML = "";
  pinCountEl.textContent = String(comments.filter((c) => !c.resolved).length);
  if (comments.length === 0) {
    commentsList.innerHTML = `<div class="empty-hint">Keine Review-Pins. Aktiviere „Pin“ über dem Viewer und klicke ins Videobild.</div>`;
    return;
  }
  comments.forEach((c, idx) => {
    const card = document.createElement("div");
    card.className = `studio-card ${c.resolved ? "resolved" : ""}`;
    card.innerHTML = `
      <div class="card-hdr">
        <span>PIN #${idx + 1} · ${formatTc(c.tick)}</span>
        <span>${c.resolved ? "ERLEDIGT" : "OFFEN"}</span>
      </div>
      <div>${escapeHtml(c.text)}</div>
    `;
    card.addEventListener("click", () => {
      stopPlayback();
      requestFrame(c.tick, { draft: false });
    });
    if (!c.resolved) {
      const resolveBtn = document.createElement("button");
      resolveBtn.className = "mini-btn";
      resolveBtn.textContent = "Abhaken";
      resolveBtn.style.marginTop = "6px";
      resolveBtn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        try {
          await fetchJson(`/api/comments/${c.id}/resolve`, { method: "POST" });
          await refreshState();
        } catch (err) {
          setStatusHint(`Pin-Fehler: ${String(err)}`);
        }
      });
      card.appendChild(resolveBtn);
    }
    commentsList.appendChild(card);
  });
}

function updateToolButtons() {
  tlToolSelect.classList.toggle("active", activeTool === "select");
  tlToolBlade.classList.toggle("active", activeTool === "blade");
  tlToolSnap.classList.toggle("snap-on", snappingEnabled);
  tlToolSnap.classList.toggle("active", false);
  tracksContainer.classList.toggle("blade-mode", activeTool === "blade");
}

// Switch right inspector tab
function switchRightTab(tab: string) {
  activeRightTab = tab;
  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((b) => {
    b.classList.toggle("active", b.dataset.tab === tab);
  });
  document.querySelectorAll(".inspector-panel").forEach((p) => {
    p.classList.add("hidden");
  });
  document.getElementById(`tab-${tab}`)!.classList.remove("hidden");
  if (tab === "linter") void runLinter();
  if (tab === "scopes") void refreshScopes();
  if (tab === "keyframes") {
    const found = findClipAndTrack(selectedClipId);
    if (found) keyframeEditor.syncClip(found.clip, found.track.kind === "audio");
    keyframeEditor.updatePlayhead(currentTick);
  }
  if (tab === "fairlight") {
    void studioV4.refreshFairlight();
    syncAudioEditorClips();
    void audioEditor.refreshActiveAnalysis();
  }
  if (tab === "captions") {
    void captionsStudio.refreshActive();
  }
  if (tab === "sync" || tab === "deliver") {
    deliverSync.syncProjectContext();
  }
  if (tab === "ai") void studioV4.refreshAiStatus();
}

document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
  btn.addEventListener("click", () => switchRightTab(btn.dataset.tab!));
});

// Left dock tabs (Media Pool / Chapters)
document.querySelectorAll<HTMLButtonElement>("[data-left-tab]").forEach((btn) => {
  btn.addEventListener("click", () => {
    const t = btn.dataset.leftTab!;
    document.querySelectorAll("[data-left-tab]").forEach((b) => {
      b.classList.remove("active");
    });
    btn.classList.add("active");
    document.getElementById("left-tab-media")!.classList.toggle("hidden", t !== "media");
    document.getElementById("left-tab-markers")!.classList.toggle("hidden", t !== "markers");
  });
});

// Bottom DaVinci Resolve Studio Page Switcher Bar
document.querySelectorAll<HTMLButtonElement>(".page-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const page = btn.dataset.page!;
    document.querySelectorAll(".page-btn").forEach((b) => {
      b.classList.remove("active");
    });
    btn.classList.add("active");

    if (page === "admin") {
      stopPlayback();
      void adminCtrl.open();
      return;
    }

    lastStudioPage = page;
    if (adminCtrl.isOpen()) {
      adminCtrl.close();
    }

    if (page === "media" || page === "edit") {
      upperDeck.classList.remove("hide-left");
      setChromaLive(false);
      switchRightTab("video");
    } else if (page === "keyer") {
      upperDeck.classList.add("hide-left");
      switchRightTab("chroma");
      setChromaLive(true, chromaViewMode);
    } else if (page === "color") {
      upperDeck.classList.add("hide-left");
      setChromaLive(false);
      switchRightTab("scopes");
      void refreshScopes();
    } else if (page === "fairlight") {
      upperDeck.classList.add("hide-left");
      setChromaLive(false);
      switchRightTab("fairlight");
    } else if (page === "ai") {
      upperDeck.classList.remove("hide-left");
      setChromaLive(false);
      switchRightTab("ai");
    } else if (page === "qc") {
      upperDeck.classList.remove("hide-left");
      setChromaLive(false);
      switchRightTab("linter");
    } else if (page === "deliver") {
      upperDeck.classList.add("hide-left");
      setChromaLive(false);
      switchRightTab("deliver");
      void runLinter();
    }
  });
});

// Viewer Quick Chroma Pills
document.querySelectorAll<HTMLButtonElement>(".qvm-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const m = btn.dataset.qvm!;
    if (m === "timeline") {
      setChromaLive(false);
    } else {
      switchRightTab("chroma");
      setChromaLive(true, m);
    }
  });
});

// Timeline Toolbar Controls
tlToolSelect.addEventListener("click", () => {
  activeTool = "select";
  updateToolButtons();
  setStatusHint("Auswahl-Werkzeug (A): Clips ziehen = Verschieben · Ränder = Trimmen");
});
tlToolBlade.addEventListener("click", () => {
  activeTool = "blade";
  updateToolButtons();
  setStatusHint("Rasierklinge (B): In einen Clip klicken zum Schneiden");
});
tlToolSnap.addEventListener("click", () => {
  snappingEnabled = !snappingEnabled;
  updateToolButtons();
  setStatusHint(`Magnetisches Snapping: ${snappingEnabled ? "AN" : "AUS"}`);
});
tlBtnDelete.addEventListener("click", () => void deleteSelectedClip());
btnUndo.addEventListener("click", () => void doUndo());
btnRedo.addEventListener("click", () => void doRedo());

// Video Transform Inputs
for (const inp of [inPosX, inPosY, inScaleX, inScaleY, inRot, inOpacity]) {
  inp.addEventListener("change", () => void commitTransformInputs());
}
btnResetTransform.addEventListener("click", () => {
  if (!selectedClipId) return;
  inPosX.value = "0.0";
  inPosY.value = "0.0";
  inScaleX.value = "1.000";
  inScaleY.value = "1.000";
  inRot.value = "0.0";
  inOpacity.value = "100";
  void commitTransformInputs();
});

// Chroma Keyer Controls
document.querySelectorAll<HTMLButtonElement>(".vm-btn").forEach((btn) => {
  btn.addEventListener("click", () => setChromaLive(true, btn.dataset.vm!));
});
chromaActiveToggle.addEventListener("change", () => setChromaLive(chromaActiveToggle.checked));

const sliderDefaults: Array<[HTMLInputElement, number]> = [
  [slClipBlack, 0.08],
  [slClipWhite, 0.86],
  [slDespill, 0.85],
  [slChoke, 0.0],
  [slLightWrap, 0.18],
  [slShadow, 0.22],
];
for (const [sl, defVal] of sliderDefaults) {
  sl.addEventListener("input", () => {
    updateSliderLabels();
    if (!chromaActiveToggle.checked) setChromaLive(true);
    else void requestChromaPreview();
  });
  sl.addEventListener("change", () => void commitChromaParams());
  sl.addEventListener("dblclick", () => {
    sl.value = String(defVal);
    updateSliderLabels();
    void requestChromaPreview();
    void commitChromaParams();
  });
}

document.getElementById("btn-chroma-prescan")!.addEventListener("click", async () => {
  const target = getSelectedChromaTarget();
  if (!target) return;
  try {
    const scan = await fetchJson<{ suggested_params: ChromaKeyParams; recommend_ibk: boolean }>("/api/chroma/prescan", {
      method: "POST",
      body: JSON.stringify({ asset_id: target.assetId, tick: currentTick }),
    });
    const p = scan.suggested_params;
    chromaKeyColor = p.key_color;
    chromaUseIbk = p.use_ibk;
    slClipBlack.value = String(p.clip_black);
    slClipWhite.value = String(p.clip_white);
    slDespill.value = String(p.despill_strength);
    slChoke.value = String(p.choke_px);
    slLightWrap.value = String(p.light_wrap_intensity);
    slShadow.value = String(p.soft_shadow_opacity);
    updateSliderLabels();
    setChromaLive(true, chromaViewMode);
    await commitChromaParams();
  } catch (err) {
    chromaCommitStatus.textContent = `Auto-Scan fehlgeschlagen: ${String(err)}`;
  }
});

// Sync vertical scroll between track headers and clip lanes (both directions via wheel)
timelineLanesScroll.addEventListener("scroll", () => {
  if (isRenderingTimeline) return;
  trackHeadersList.scrollTop = timelineLanesScroll.scrollTop;
});
trackHeadersList.addEventListener(
  "wheel",
  (e) => {
    timelineLanesScroll.scrollTop += e.deltaY;
  },
  { passive: true },
);

// Timeline scrubbing (Ruler + Playhead Cap + Empty Lanes click & drag)
function startTimelineScrub(ev: PointerEvent, captureEl: HTMLElement) {
  if (ev.button !== 0) return;
  ev.preventDefault();
  stopPlayback();
  isScrubbingTimeline = true;
  try {
    captureEl.setPointerCapture(ev.pointerId);
  } catch {
    // ignore
  }
  scrubFromTimelinePointer(ev.clientX, true);
}

timecodeRuler.addEventListener("pointerdown", (e) => {
  if ((e.target as HTMLElement).closest(".ruler-marker")) return;
  startTimelineScrub(e, timecodeRuler);
});
playheadCap.addEventListener("pointerdown", (e) => {
  e.stopPropagation();
  startTimelineScrub(e, playheadCap);
});
tracksContainer.addEventListener("pointerdown", (e) => {
  if ((e.target as HTMLElement).closest(".nle-clip")) return;
  startTimelineScrub(e, tracksContainer);
});

window.addEventListener("pointermove", (e) => {
  if (activeDrag) {
    handleClipDragMove(e);
    return;
  }
  if (isScrubbingTimeline) {
    scrubFromTimelinePointer(e.clientX, true);
  }
});

window.addEventListener("pointerup", () => {
  if (activeDrag) {
    void finishClipDrag();
    return;
  }
  if (isScrubbingTimeline) {
    isScrubbingTimeline = false;
    // Settle crisp full-res 1080p frame on release
    requestFrame(currentTick, { draft: false });
  }
});

window.addEventListener("pointercancel", () => {
  if (activeDrag) {
    void finishClipDrag();
  }
  isScrubbingTimeline = false;
});

tlZoomSlider.addEventListener("input", () => {
  tlZoomVal.textContent = `${tlZoomSlider.value}%`;
  renderTimeline();
  updatePlayheadUi(currentTick);
});

// Viewer overlays & zoom
btnSafezone.addEventListener("click", () => {
  const on = btnSafezone.classList.toggle("active");
  safezoneOverlay.classList.toggle("hidden", !on);
});
btnThirds.addEventListener("click", () => {
  const on = btnThirds.classList.toggle("active");
  thirdsOverlay.classList.toggle("hidden", !on);
});
btnPinMode.addEventListener("click", () => {
  pinModeActive = btnPinMode.classList.toggle("active");
  canvasStage.classList.toggle("pin-cursor", pinModeActive);
  if (pinModeActive) switchRightTab("review");
});
zoomSelect.addEventListener("change", applyViewerZoom);

// Spatial review pin on video canvas
canvas.addEventListener("click", (e) => {
  if (!pinModeActive && activeRightTab !== "review") return;
  const rect = canvas.getBoundingClientRect();
  const x = (e.clientX - rect.left) / rect.width;
  const y = (e.clientY - rect.top) / rect.height;
  pendingPin = { tick: currentTick, x, y };
  switchRightTab("review");
  composerMeta.textContent = `PIN @ ${formatTc(currentTick)} (${Math.round(x * 100)}%, ${Math.round(y * 100)}%)`;
  composer.classList.remove("hidden");
  commentInput.focus();
});

document.getElementById("btn-cancel-comment")!.addEventListener("click", () => {
  pendingPin = null;
  commentInput.value = "";
  composer.classList.add("hidden");
});
document.getElementById("btn-submit-comment")!.addEventListener("click", async () => {
  if (!pendingPin || !commentInput.value.trim()) return;
  try {
    await fetchJson("/api/comments", {
      method: "POST",
      body: JSON.stringify({
        tick: pendingPin.tick,
        x_norm: pendingPin.x,
        y_norm: pendingPin.y,
        text: commentInput.value.trim(),
        author: "human_reviewer",
      }),
    });
    pendingPin = null;
    commentInput.value = "";
    composer.classList.add("hidden");
    await refreshState();
  } catch (err) {
    setStatusHint(`Kommentar-Fehler: ${String(err)}`);
  }
});

// Transport controls & Frame-indexed Scrubber
scrubber.addEventListener("input", () => {
  stopPlayback();
  requestFrame(frameIndexToTick(Number(scrubber.value)), { draft: true });
});
scrubber.addEventListener("change", () => {
  requestFrame(frameIndexToTick(Number(scrubber.value)), { draft: false });
});

document.getElementById("btn-start")!.addEventListener("click", () => {
  stopPlayback();
  requestFrame(0, { draft: false });
});
document.getElementById("btn-end")!.addEventListener("click", () => {
  stopPlayback();
  requestFrame(maxPlayableTick(), { draft: false });
});
document.getElementById("btn-prev")!.addEventListener("click", () => {
  stopPlayback();
  requestFrame(currentTick - ticksPerFrame(), { draft: false });
});
document.getElementById("btn-next")!.addEventListener("click", () => {
  stopPlayback();
  requestFrame(currentTick + ticksPerFrame(), { draft: false });
});
document.getElementById("btn-refresh")!.addEventListener("click", () => void refreshState());
document.getElementById("btn-run-lint")!.addEventListener("click", () => void runLinter());
document.getElementById("btn-refresh-scopes")!.addEventListener("click", () => void refreshScopes());

btnLoop.addEventListener("click", () => {
  loopPlayback = btnLoop.classList.toggle("active");
});

branchSelect.addEventListener("change", async () => {
  stopPlayback();
  try {
    await fetchJson("/api/branch/checkout", {
      method: "POST",
      body: JSON.stringify({ name: branchSelect.value }),
    });
    await refreshState();
  } catch (err) {
    setStatusHint(`Branch-Wechsel fehlgeschlagen: ${String(err)}`);
  }
});

function stopPlayback() {
  playSessionId += 1;
  stopAudioSource();
  if (!playing) return;
  playing = false;
  btnPlay.classList.remove("playing");
  iconPlay.classList.remove("hidden");
  iconPause.classList.add("hidden");
  if (playRafId !== null) {
    cancelAnimationFrame(playRafId);
    playRafId = null;
  }
  audioEditor.syncPlayState(false);
}

function playbackLoop(nowMs: number) {
  if (!playing) return;
  updateLiveVuMeter();

  const elapsedSec =
    audioPlaybackActive && audioCtx && audioCtx.state === "running"
      ? Math.max(0, audioCtx.currentTime - playStartCtxTime)
      : (nowMs - playStartWallMs) / 1000;

  let target = playStartTick + Math.round(elapsedSec * TICKS_PER_SEC);
  const maxTick = maxPlayableTick();

  if (target > maxTick) {
    if (loopPlayback) {
      playStartWallMs = nowMs;
      playStartTick = 0;
      target = 0;
      stopAudioSource();
      void startSyncedAudio(playSessionId, 0);
    } else {
      stopPlayback();
      requestFrame(maxTick, { draft: false });
      return;
    }
  }

  const snapped = snapTickToFrame(target);
  if (snapped !== currentTick) {
    requestFrame(snapped, { draft: true });
  }
  playRafId = requestAnimationFrame(playbackLoop);
}

function togglePlay() {
  if (playing) {
    stopPlayback();
    requestFrame(currentTick, { draft: false });
    return;
  }

  // Unlock/resume AudioContext synchronously inside user gesture (critical for Firefox!)
  const ctxAudio = ensureAudioContext();
  if (ctxAudio.state === "suspended") {
    void ctxAudio.resume();
  }

  playing = true;
  playSessionId += 1;
  const mySession = playSessionId;
  btnPlay.classList.add("playing");
  iconPlay.classList.add("hidden");
  iconPause.classList.remove("hidden");

  if (currentTick >= maxPlayableTick()) {
    currentTick = 0;
  }
  playStartWallMs = performance.now();
  playStartTick = currentTick;
  void startSyncedAudio(mySession, currentTick / TICKS_PER_SEC);
  audioEditor.syncPlayState(true);
  playRafId = requestAnimationFrame(playbackLoop);
}

btnPlay.addEventListener("click", togglePlay);

// Master Audio Controls (Mute + Volume Slider)
btnAudioMute.addEventListener("click", () => {
  ensureAudioContext();
  masterMuted = !masterMuted;
  applyMasterGain();
  setStatusHint(masterMuted ? "Master-Audio stummgeschaltet" : `Master-Audio aktiv (${Math.round(masterVolume * 100)}%)`);
});
masterVolumeSlider.addEventListener("input", () => {
  ensureAudioContext();
  masterVolume = Math.max(0, Math.min(1, Number(masterVolumeSlider.value) / 100));
  if (masterVolume > 0 && masterMuted) masterMuted = false;
  applyMasterGain();
});

// Add Track Buttons (Timeline Toolbar)
btnAddVideoTrack.addEventListener("click", () => void addTrack("video"));
btnAddAudioTrack.addEventListener("click", () => void addTrack("audio"));

// Media Import Button + File Picker + Drag & Drop from Explorer
btnImportMedia.addEventListener("click", () => mediaFileInput.click());
mediaDropBar.addEventListener("click", (e) => {
  if ((e.target as HTMLElement).closest(".drop-autoplace")) return;
  mediaFileInput.click();
});
mediaFileInput.addEventListener("change", () => {
  if (mediaFileInput.files && mediaFileInput.files.length > 0) {
    void uploadMediaFiles(mediaFileInput.files);
    mediaFileInput.value = "";
  }
});

for (const dropEl of [mediaDropBar, mediaPoolList]) {
  dropEl.addEventListener("dragover", (e) => {
    if (!(e.dataTransfer?.types?.includes("Files") ?? false)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    dropEl.classList.add("drag-over");
  });
  dropEl.addEventListener("dragleave", () => dropEl.classList.remove("drag-over"));
  dropEl.addEventListener("drop", async (e) => {
    dropEl.classList.remove("drag-over");
    if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
      e.preventDefault();
      await uploadMediaFiles(e.dataTransfer.files);
    }
  });
}

// Keyboard Shortcuts (DaVinci Resolve Studio conventions)
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && adminCtrl.isOpen()) {
    adminCtrl.close();
    document.querySelectorAll<HTMLButtonElement>(".page-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.page === lastStudioPage);
    });
    return;
  }
  if (adminCtrl.isOpen() || audioEditor.isOpen() || studioV4.isModalOpen()) return;

  const tag = (document.activeElement?.tagName ?? "").toLowerCase();
  if (tag === "textarea" || tag === "input" || tag === "select") return;

  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
    e.preventDefault();
    if (e.shiftKey) void doRedo();
    else void doUndo();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "y") {
    e.preventDefault();
    void doRedo();
    return;
  }

  if (e.code === "Space" || e.key === "k" || e.key === "K") {
    e.preventDefault();
    togglePlay();
  } else if (e.key === "ArrowLeft" || e.key === "j" || e.key === "J") {
    e.preventDefault();
    stopPlayback();
    requestFrame(currentTick - ticksPerFrame(), { draft: false });
  } else if (e.key === "ArrowRight" || e.key === "l" || e.key === "L") {
    e.preventDefault();
    stopPlayback();
    requestFrame(currentTick + ticksPerFrame(), { draft: false });
  } else if (e.key === "Home") {
    e.preventDefault();
    stopPlayback();
    requestFrame(0, { draft: false });
  } else if (e.key === "End") {
    e.preventDefault();
    stopPlayback();
    requestFrame(maxPlayableTick(), { draft: false });
  } else if (e.key === "a" || e.key === "A") {
    activeTool = "select";
    updateToolButtons();
  } else if (e.key === "b" || e.key === "B") {
    activeTool = "blade";
    updateToolButtons();
  } else if (e.key === "n" || e.key === "N") {
    snappingEnabled = !snappingEnabled;
    updateToolButtons();
  } else if (e.shiftKey && e.key.toLowerCase() === "m") {
    e.preventDefault();
    ensureAudioContext();
    masterMuted = !masterMuted;
    applyMasterGain();
  } else if (e.key === "Delete" || e.key === "Backspace") {
    if (selectedClipId) {
      e.preventDefault();
      void deleteSelectedClip();
    }
  }
});

// Keep timeline filmstrips sized nicely on window resize
let resizeTimer: number | null = null;
window.addEventListener("resize", () => {
  if (resizeTimer !== null) window.clearTimeout(resizeTimer);
  resizeTimer = window.setTimeout(() => {
    renderTimeline();
    updatePlayheadUi(currentTick);
  }, 150);
});

updateSliderLabels();
drawVuMeter(0);
updateAudioUiIndicators(false);

// Bind 3-Way Color Wheels, Primary Sliders, Fusion Node-Graph Buttons & Deliver Export
bindColorWheel(wheelLiftCanvas, "lift", slLiftY, 0);
bindColorWheel(wheelGammaCanvas, "gamma", slGammaY, 1);
bindColorWheel(wheelGainCanvas, "gain", slGainY, 1);
drawAllColorWheels();

const cgSliders: Array<[HTMLInputElement, number]> = [
  [slCgExp, 0],
  [slCgCon, 1],
  [slCgSat, 1],
  [slCgTemp, 0],
  [slCgTint, 0],
];
for (const [sl, defVal] of cgSliders) {
  sl.addEventListener("input", () => {
    updateColorGradeReadouts();
    void requestColorPreview();
  });
  sl.addEventListener("change", () => void commitColorGrade());
  sl.addEventListener("dblclick", () => {
    sl.value = String(defVal);
    updateColorGradeReadouts();
    void requestColorPreview();
    void commitColorGrade();
  });
}

colorClipSelect.addEventListener("change", () => {
  if (colorClipSelect.value) {
    loadColorGradeFromClip(colorClipSelect.value);
    const f = findClipAndTrack(colorClipSelect.value);
    if (f) {
      selectedClipId = f.clip.id;
      renderFxNodeGraph();
    }
  }
});

chromaClipSelect.addEventListener("change", () => {
  const t = getSelectedChromaTarget();
  if (t) {
    selectedClipId = t.clipId;
    renderFxNodeGraph();
  }
});

btnResetGrade.addEventListener("click", () => {
  wheelState.lift = { dx: 0, dy: 0, y: 0 };
  wheelState.gamma = { dx: 0, dy: 0, y: 1 };
  wheelState.gain = { dx: 0, dy: 0, y: 1 };
  slLiftY.value = "0";
  slGammaY.value = "1";
  slGainY.value = "1";
  slCgExp.value = "0";
  slCgCon.value = "1";
  slCgSat.value = "1";
  slCgTemp.value = "0";
  slCgTint.value = "0";
  drawAllColorWheels();
  void requestColorPreview();
  void commitColorGrade();
});

btnNodeAddKeyer.addEventListener("click", async () => {
  const clip = resolveActiveFxClip();
  if (!clip) return;
  try {
    chromaClipSelect.value = `${clip.id}::${clip.asset_id}`;
    await commitChromaParams();
  } catch (err) {
    setStatusHint(`Keyer-Node-Fehler: ${String(err)}`);
  }
});

btnNodeAddColor.addEventListener("click", async () => {
  const clip = resolveActiveFxClip();
  if (!clip) return;
  try {
    colorClipSelect.value = clip.id;
    await commitColorGrade();
    setChromaLive(false);
    switchRightTab("scopes");
  } catch (err) {
    setStatusHint(`Color-Node-Fehler: ${String(err)}`);
  }
});

btnExportStart.addEventListener("click", () => void startMp4Export());
btnExportCancel.addEventListener("click", async () => {
  if (!activeExportJobId) return;
  try {
    await fetchJson(`/api/export/cancel/${activeExportJobId}`, { method: "POST" });
  } catch (err) {
    expDetailLog.textContent = `Abbruch fehlgeschlagen: ${String(err)}`;
  }
});
btnExportDownload.addEventListener("click", async () => {
  if (!completedExportJobId) return;
  try {
    const res = await fetch(`/api/export/download/${completedExportJobId}`, {
      headers: { "X-AetherCut-Token": sessionToken },
    });
    if (!res.ok) throw new Error(await res.text());
    const blob = await res.blob();
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = completedExportFilename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 5000);
  } catch (err) {
    expDetailLog.textContent = `Download fehlgeschlagen: ${String(err)}`;
  }
});

const refreshAudioMixNow = async () => {
  audioRawWavRev = null;
  audioDecodedRev = null;
  audioBuffer = null;
  if (summary) {
    await preloadAudioMixBytes(summary.revision_id);
  }
};

const setAudioMasterBypassAb = async (bypass: boolean) => {
  if (audioMasterBypassAb === bypass) return;
  const wasPlaying = playing;
  const resumeSession = playSessionId;
  const resumeTick = currentTick;
  if (wasPlaying) {
    stopAudioSource();
  }
  audioMasterBypassAb = bypass;
  await refreshAudioMixNow();
  if (wasPlaying && playing && playSessionId === resumeSession) {
    await startSyncedAudio(resumeSession, Math.max(0, resumeTick / TICKS_PER_SEC));
  }
};

const studioV4 = initStudioV4({
  fetchJson,
  refreshState,
  refreshAudioMix: refreshAudioMixNow,
  setAudioMasterBypass: setAudioMasterBypassAb,
  getAvailableAudioClips: () => {
    const out: Array<{ id: string; label: string }> = [];
    if (!details) return out;
    for (const tr of details.tracks) {
      for (const c of tr.clips) {
        const asset = details.assets.find((a) => a.id === c.asset_id);
        if (asset && (asset.kind === "audio" || asset.kind === "video")) {
          out.push({ id: c.id, label: `${tr.name} · ${c.id}` });
        }
      }
    }
    return out;
  },
  onProjectChanged: () => {
    audioMasterBypassAb = false;
    clearProjectMediaCaches();
  },
  getPlayheadTick: () => currentTick,
  getSelectedClipId: () => selectedClipId,
  openAdminRouting: () => {
    stopPlayback();
    void adminCtrl.open();
  },
  setStatusHint,
  doUndo,
});

const keyframeEditor = initKeyframeEditor({
  fetchJson,
  refreshState,
  refreshAudioMix: refreshAudioMixNow,
  getPlayheadTick: () => currentTick,
  seekPlayhead: (tick: number) => {
    stopPlayback();
    requestFrame(tick, { draft: false });
  },
  openKeyframesTab: () => switchRightTab("keyframes"),
  setStatusHint,
});

const layoutMgr = initLayoutResizers(() => {
  renderTimeline();
});

const audioEditor = initAudioEditor({
  fetchJson,
  refreshState,
  refreshAudioMix: refreshAudioMixNow,
  refreshFairlight: () => studioV4.refreshFairlight(),
  getPlayheadTick: () => currentTick,
  seekPlayhead: (tick: number) => {
    stopPlayback();
    requestFrame(tick, { draft: false });
  },
  togglePlay,
  isPlaying: () => playing,
  formatTc,
  doUndo,
  openGainKeyframes: () => {
    keyframeEditor.focusChannel("gain_db");
    switchRightTab("keyframes");
  },
  setStatusHint,
});

const captionsStudio = initCaptionsStudio({
  fetchJson,
  getToken: () => sessionToken,
  getAssets: () => details?.assets ?? [],
  getSelectedAssetId: () => findClipAndTrack(selectedClipId)?.clip.asset_id ?? null,
  seekPlayhead: (tick: number) => {
    stopPlayback();
    requestFrame(tick, { draft: false });
  },
  formatTc,
  refreshState,
  refreshAudioMix: refreshAudioMixNow,
  openAdminModels: () => {
    stopPlayback();
    void adminCtrl.open("models");
  },
  setStatusHint,
});

const deliverSync = initDeliverAndSync({
  fetchJson,
  getToken: () => sessionToken,
  getProjectCanvas: () => {
    const c = details?.canvas;
    const fps = c && c.fps.den > 0 ? c.fps.num / c.fps.den : fpsValue();
    return {
      width: c?.width ?? summary?.resolution[0] ?? 1920,
      height: c?.height ?? summary?.resolution[1] ?? 1080,
      fps,
      durationSec: summary?.duration_sec ?? 0,
    };
  },
  getAssets: () => details?.assets ?? [],
  getMarkerCount: () => details?.markers.length ?? 0,
  refreshState,
  refreshAudioMix: refreshAudioMixNow,
  setStatusHint,
});

// Wire all Audio-Editor Popup Launcher buttons (Topbar, Timeline Toolbar, Fairlight Tab)
for (const btnId of ["btn-open-audio-editor", "btn-tl-audio-editor", "btn-fl-open-popup"]) {
  document.getElementById(btnId)?.addEventListener("click", () => {
    syncAudioEditorClips();
    audioEditor.open(selectedClipId);
  });
}

window.addEventListener("keydown", (e) => {
  if (adminCtrl.isOpen()) return;
  if ((e.ctrlKey || e.metaKey) && (e.key === "s" || e.key === "S")) {
    e.preventDefault();
    void studioV4.quickSaveProject();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (e.key === "o" || e.key === "O")) {
    e.preventDefault();
    void studioV4.openProjectModal();
    return;
  }
  if (audioEditor.isOpen() || studioV4.isModalOpen()) return;
  if (e.shiftKey && (e.key === "A" || e.key === "a")) {
    const tag = (e.target as HTMLElement | null)?.tagName ?? "";
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    e.preventDefault();
    syncAudioEditorClips();
    audioEditor.open(selectedClipId);
  }
});

void bootstrap().catch((err) => {
  setStatusHint(`Bootstrap fehlgeschlagen: ${String(err)}`);
});
