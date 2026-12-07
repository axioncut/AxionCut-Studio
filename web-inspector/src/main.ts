import { decodeQoi } from "./qoi";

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
  blend_mode: string;
  transform: {
    position: unknown;
    scale: unknown;
    opacity: unknown;
  };
  fx_graph: {
    nodes: Array<{ id: string; op: string; enabled: boolean }>;
  };
}

interface FullTrack {
  id: string;
  name: string;
  kind: string;
  clips: FullClip[];
}

interface ProjectDetails {
  name: string;
  revision_id: number;
  assets: AssetRecord[];
  markers: MarkerRecord[];
  tracks: FullTrack[];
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

const TICKS_PER_SEC = 7_056_000_000;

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
const revDisplay = document.getElementById("rev-display")!;
const branchSelect = document.getElementById("branch-select") as HTMLSelectElement;
const viewerModeBadge = document.getElementById("viewer-mode-badge")!;
const activeClipInd = document.getElementById("active-clip-indicator")!;

const upperDeck = document.getElementById("upper-deck")!;
const mediaPoolList = document.getElementById("left-tab-media")!;
const markersList = document.getElementById("left-tab-markers")!;
const mediaCountEl = document.getElementById("media-count")!;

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

const trackHeadersList = document.getElementById("track-headers-list")!;
const tracksContainer = document.getElementById("tracks-container")!;
const timecodeRuler = document.getElementById("timecode-ruler")!;
const timelineLanesInner = document.getElementById("timeline-lanes-inner")!;
const timelinePlayhead = document.getElementById("timeline-playhead")!;
const tlZoomSlider = document.getElementById("tl-zoom") as HTMLInputElement;
const tlZoomVal = document.getElementById("tl-zoom-val")!;

// Right Inspector elements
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

// App state
let summary: ProjectSummary | null = null;
let details: ProjectDetails | null = null;
let comments: ReviewComment[] = [];
let sessionToken = "";
let currentTick = 0;
let playing = false;
let loopPlayback = true;
let pinModeActive = false;
let playTimer: number | null = null;
let ws: WebSocket | null = null;
let wsReady = false;
let lastRequestStart = 0;
let pendingPin: { tick: number; x: number; y: number } | null = null;
let selectedClipId: string | null = null;
let isDraggingTimeline = false;
let activeRightTab = "video";

let chromaViewMode = "four_up";
let chromaKeyColor: [number, number, number] = [0.14, 0.76, 0.16];
let chromaUseIbk = true;
let chromaPreviewInFlight = false;
let chromaPreviewDirty = false;
let scopeTimer: number | null = null;

function formatTc(tick: number): string {
  const fps = summary ? summary.fps[0] / summary.fps[1] : 30;
  const totalSec = Math.max(0, tick / TICKS_PER_SEC);
  const totalFrames = Math.floor(totalSec * fps + 1e-6);
  const fInt = Math.max(1, Math.round(fps));
  const ff = totalFrames % fInt;
  const ss = Math.floor(totalFrames / fInt) % 60;
  const mm = Math.floor(totalFrames / (fInt * 60)) % 60;
  const hh = Math.floor(totalFrames / (fInt * 3600));
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(hh)}:${p(mm)}:${p(ss)}:${p(ff)}`;
}

function ticksPerFrame(): number {
  if (!summary) return Math.round(TICKS_PER_SEC / 30);
  return Math.round((TICKS_PER_SEC * summary.fps[1]) / summary.fps[0]);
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

function drawQoiToCanvas(qoiBytes: Uint8Array) {
  const decoded = decodeQoi(qoiBytes);
  if (canvas.width !== decoded.width || canvas.height !== decoded.height) {
    canvas.width = decoded.width;
    canvas.height = decoded.height;
  }
  ctx.putImageData(
    new ImageData(new Uint8ClampedArray(decoded.rgba), decoded.width, decoded.height),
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
    canvas.style.maxHeight = "calc(100vh - 350px)";
  } else {
    const scale = Number(z) / 100;
    canvas.style.maxWidth = "none";
    canvas.style.maxHeight = "none";
    canvas.style.width = `${Math.round(canvas.width * scale)}px`;
    canvas.style.height = `${Math.round(canvas.height * scale)}px`;
  }
}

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
  await refreshState();
  connectWebSocket();
}

async function refreshState() {
  summary = await fetchJson<ProjectSummary>("/api/summary");
  details = await fetchJson<ProjectDetails>("/api/project");
  comments = await fetchJson<ReviewComment[]>("/api/comments");

  const fpsVal = (summary.fps[0] / summary.fps[1]).toFixed(2);
  projectNameEl.textContent = summary.name;
  tlProjectLabel.textContent = `${summary.name} (${summary.tracks.length} Tracks)`;
  projectSpecEl.textContent = `${summary.resolution[0]}×${summary.resolution[1]} · ${fpsVal} fps · Rec.709`;
  revDisplay.textContent = `REV ${summary.revision_id}`;
  durDisplay.textContent = formatTc(summary.duration_ticks);
  scrubber.max = String(Math.max(1, summary.duration_ticks));

  populateChromaClips();
  renderMediaPool();
  renderMarkers();
  renderTimeline();
  renderComments();
  void runLinter();
  updatePlayheadUi(currentTick);
  requestFrame(currentTick);
}

function renderMediaPool() {
  mediaPoolList.innerHTML = "";
  if (!details) return;
  mediaCountEl.textContent = String(details.assets.length);
  for (const asset of details.assets) {
    const item = document.createElement("div");
    const k = asset.kind.toLowerCase();
    item.className = `media-item kind-${k}`;
    const fname = asset.path.split(/[\\/]/).pop() ?? asset.id;
    const dim = asset.width && asset.height ? `${asset.width}×${asset.height}` : "Audio 48kHz";
    const dur = `${(asset.duration_ticks / TICKS_PER_SEC).toFixed(1)}s`;
    item.innerHTML = `
      <div class="media-top">
        <span class="media-name" title="${asset.path}">${asset.id}</span>
        <div>
          ${asset.is_vfr ? `<span class="media-tag vfr">VFR</span>` : ""}
          <span class="media-tag">${asset.kind.toUpperCase()}</span>
        </div>
      </div>
      <div class="media-meta">${fname} · ${dim} · ${dur}</div>
    `;
    mediaPoolList.appendChild(item);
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
        <div class="media-name">${m.label}</div>
        <div class="media-meta">${formatTc(m.tick)}</div>
      </div>
    `;
    row.addEventListener("click", () => requestFrame(m.tick));
    markersList.appendChild(row);
  }
}

function renderTimeline() {
  trackHeadersList.innerHTML = "";
  tracksContainer.innerHTML = "";
  timecodeRuler.innerHTML = "";
  if (!summary || !details) return;

  const totalSec = Math.max(0.5, summary.duration_sec);
  const zoomPct = Number(tlZoomSlider.value);
  timelineLanesInner.style.width = `${zoomPct}%`;

  // Render Ruler Ticks
  const stepSec = zoomPct >= 220 ? 0.5 : 1.0;
  for (let s = 0; s <= totalSec + 0.001; s += stepSec) {
    const pct = Math.min(100, (s / totalSec) * 100);
    const isMajor = Math.abs(s - Math.round(s)) < 0.01;
    const tickEl = document.createElement("div");
    tickEl.className = `ruler-tick ${isMajor ? "major" : "minor"}`;
    tickEl.style.left = `${pct}%`;
    timecodeRuler.appendChild(tickEl);
    if (isMajor && s < totalSec - 0.15) {
      const lbl = document.createElement("span");
      lbl.className = "ruler-label";
      lbl.style.left = `${pct}%`;
      lbl.textContent = formatTc(Math.round(s * TICKS_PER_SEC));
      timecodeRuler.appendChild(lbl);
    }
  }
  // Chapter marker diamonds in ruler
  for (const m of details.markers) {
    const pct = Math.max(0, Math.min(100, (m.tick / Math.max(1, summary.duration_ticks)) * 100));
    const flag = document.createElement("div");
    flag.className = "ruler-marker";
    flag.style.left = `${pct}%`;
    flag.title = `${m.label} (${formatTc(m.tick)})`;
    flag.addEventListener("click", (e) => {
      e.stopPropagation();
      requestFrame(m.tick);
    });
    timecodeRuler.appendChild(flag);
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

  for (const { track, badge, isAudio } of ordered) {
    // Left Header Row
    const hdr = document.createElement("div");
    hdr.className = "track-hdr-row";
    hdr.innerHTML = `
      <span class="track-badge ${isAudio ? "audio" : ""}">${badge}</span>
      <span class="track-hdr-name" title="${track.name}">${track.name}</span>
      <div class="track-ms"><span class="ms-pill">M</span><span class="ms-pill">S</span></div>
    `;
    trackHeadersList.appendChild(hdr);

    // Right Clip Lane
    const lane = document.createElement("div");
    lane.className = "track-lane";
    for (const clip of track.clips) {
      const startSec = clip.timeline_start / TICKS_PER_SEC;
      const durSec = clip.duration / TICKS_PER_SEC;
      const hasChroma = clip.fx_graph.nodes.some((n) => n.enabled && n.op.toLowerCase().includes("chroma"));
      const asset = assetMap.get(clip.asset_id);
      const isGfx = asset && asset.color_branch.toLowerCase() === "graphics" && asset.kind.toLowerCase() === "image";

      const bar = document.createElement("div");
      let kindCls = "";
      if (isAudio) kindCls = "kind-audio";
      else if (hasChroma) kindCls = "kind-keyer";
      else if (isGfx) kindCls = "kind-gfx";

      bar.className = `nle-clip ${kindCls} ${selectedClipId === clip.id ? "selected" : ""}`;
      bar.style.left = `${(startSec / totalSec) * 100}%`;
      bar.style.width = `${Math.max(0.8, (durSec / totalSec) * 100)}%`;
      bar.innerHTML = `
        <span class="clip-title">${clip.id}</span>
        ${hasChroma ? `<span class="clip-fx-badge">KEY</span>` : ""}
      `;
      bar.title = `${clip.id} (${clip.asset_id}) · ${durSec.toFixed(2)}s`;
      bar.addEventListener("click", (e) => {
        e.stopPropagation();
        selectClip(clip, track, asset ?? null);
      });
      lane.appendChild(bar);
    }
    tracksContainer.appendChild(lane);
  }
}

function selectClip(clip: FullClip, track: FullTrack, asset: AssetRecord | null) {
  selectedClipId = clip.id;
  activeClipInd.textContent = `CLIP: ${clip.id} (${clip.asset_id})`;
  document.getElementById("clip-inspector-empty")!.classList.add("hidden");
  document.getElementById("clip-inspector-body")!.classList.remove("hidden");
  document.getElementById("ci-id")!.textContent = clip.id;
  document.getElementById("ci-asset")!.textContent = clip.asset_id;
  document.getElementById("ci-track")!.textContent = track.name;
  document.getElementById("ci-timing")!.textContent = `${formatTc(clip.timeline_start)} (${(clip.duration / TICKS_PER_SEC).toFixed(2)}s)`;
  document.getElementById("ci-branch")!.textContent = asset ? asset.color_branch.toUpperCase() : "--";
  const fxNames = clip.fx_graph.nodes.filter((n) => n.enabled).map((n) => n.op);
  document.getElementById("ci-fx")!.textContent = fxNames.length > 0 ? fxNames.join(", ") : "None";

  const fmtAnim = (v: unknown, suffix = "") => {
    if (Array.isArray(v)) return `${Number(v[0]).toFixed(1)} , ${Number(v[1]).toFixed(1)}${suffix}`;
    if (typeof v === "number") return `${(v * 100).toFixed(1)}${suffix}`;
    if (v && typeof v === "object" && "keyframes" in (v as Record<string, unknown>)) return "Keyframed (Anim)";
    return "--";
  };
  document.getElementById("ci-pos")!.textContent = fmtAnim(clip.transform.position, " px");
  document.getElementById("ci-scale")!.textContent = fmtAnim(clip.transform.scale);
  document.getElementById("ci-opacity")!.textContent = fmtAnim(clip.transform.opacity, "%");
  document.getElementById("ci-blend")!.textContent = clip.blend_mode;

  // Sync Chroma Keyer selector if video clip
  const keyVal = `${clip.id}::${clip.asset_id}`;
  for (const opt of Array.from(chromaClipSelect.options)) {
    if (opt.value === keyVal) {
      chromaClipSelect.value = keyVal;
      break;
    }
  }
  renderTimeline();
}

function updatePlayheadUi(tick: number) {
  const total = Math.max(1, summary?.duration_ticks ?? 1);
  const pct = Math.max(0, Math.min(100, (tick / total) * 100));
  timelinePlayhead.style.left = `${pct}%`;
  scrubber.value = String(tick);
  tcDisplay.textContent = formatTc(tick);
}

function scrubFromTimelinePointer(clientX: number) {
  if (!summary) return;
  const rect = timelineLanesInner.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
  requestFrame(Math.round(ratio * summary.duration_ticks));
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
  if (!val || !val.includes("::")) return null;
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
  requestFrame(currentTick);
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
    summary = await fetchJson<ProjectSummary>("/api/summary");
    revDisplay.textContent = `REV ${summary.revision_id}`;
  } catch (err) {
    chromaCommitStatus.textContent = `Fehler: ${String(err)}`;
  }
}

// LIVE COLOR SCOPES RENDERER (DaVinci Resolve Style)
async function refreshScopes() {
  try {
    const sc = await fetchJson<ColorScopesReport>(`/api/scopes?tick=${currentTick}`);
    document.getElementById("sc-avg-ire")!.textContent = `${sc.avg_luma_ire.toFixed(1)} IRE`;
    document.getElementById("sc-clip-hi")!.textContent = `${sc.clipped_highlights_pct.toFixed(1)} %`;
    document.getElementById("sc-crush-blk")!.textContent = `${sc.crushed_blacks_pct.toFixed(1)} %`;
    document.getElementById("sc-rgb-mean")!.textContent = `${Math.round(sc.mean_rgb[0] * 255)}/${Math.round(sc.mean_rgb[1] * 255)}/${Math.round(sc.mean_rgb[2] * 255)}`;
    drawLumaHistogram(sc.luma_histogram_16);
    drawRgbParade(sc.mean_rgb);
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

  // Graticule lines (0, 25, 50, 75, 100 IRE)
  g.strokeStyle = "rgba(138, 144, 158, 0.18)";
  g.lineWidth = 1;
  for (let i = 1; i <= 3; i++) {
    const y = Math.round((h * i) / 4) + 0.5;
    g.beginPath(); g.moveTo(0, y); g.lineTo(w, y); g.stroke();
  }

  const maxV = Math.max(1, ...bins);
  const bw = w / bins.length;
  for (let i = 0; i < bins.length; i++) {
    const norm = Math.sqrt(bins[i] / maxV); // gentle log-like compression for readability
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
    lintListEl.innerHTML = "";
    if (report.issues.length === 0) {
      lintListEl.innerHTML = `<div class="empty-hint">Keine technischen Fehler oder Warnungen erkannt.</div>`;
    }
    for (const iss of report.issues) {
      const card = document.createElement("div");
      card.className = `studio-card sev-${iss.severity}`;
      const tc = iss.tick !== null ? formatTc(iss.tick) : "PROJEKT";
      card.innerHTML = `
        <div class="card-hdr"><span>${iss.code}</span><span>${tc}</span></div>
        <div>${iss.message}</div>
        ${iss.suggested_fix_tool ? `<div class="micro-status" style="margin-top:4px">MCP Tool: ${iss.suggested_fix_tool}</div>` : ""}
      `;
      if (iss.tick !== null) card.addEventListener("click", () => requestFrame(iss.tick!));
      lintListEl.appendChild(card);
    }
  } catch {
    lintSummaryEl.textContent = "QC nicht verfügbar";
  }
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
      const msg = JSON.parse(ev.data);
      if (msg.type === "auth_ok") {
        wsReady = true;
        wsStatus.className = "status-chip ws-ok";
        wsStatusTxt.textContent = "GPU LIVE";
        requestFrame(currentTick);
      } else if (msg.type === "project_updated") {
        void refreshState();
      }
      return;
    }
    if (chromaActiveToggle.checked) return;

    const buf = ev.data as ArrayBuffer;
    if (buf.byteLength < 20) return;
    const hdr = new DataView(buf, 0, 20);
    const tick = Number(hdr.getBigUint64(0, true));
    drawQoiToCanvas(new Uint8Array(buf, 20));
    latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
    updatePlayheadUi(tick);
    renderPinsForTick(tick);
  };

  ws.onclose = () => {
    wsReady = false;
    wsStatus.className = "status-chip ws-warn";
    wsStatusTxt.textContent = "OFFLINE";
  };
}

function requestFrame(tick: number) {
  const maxTick = summary?.duration_ticks ?? tick;
  currentTick = Math.max(0, Math.min(tick, maxTick));
  updatePlayheadUi(currentTick);
  lastRequestStart = performance.now();

  if (chromaActiveToggle.checked) {
    void requestChromaPreview();
  } else if (ws && wsReady && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "seek", tick: currentTick }));
  } else {
    void fetchFrameHttp(currentTick);
  }

  if (activeRightTab === "scopes") {
    if (scopeTimer !== null) window.clearTimeout(scopeTimer);
    scopeTimer = window.setTimeout(() => void refreshScopes(), 120);
  }
}

async function fetchFrameHttp(tick: number) {
  const res = await fetch(`/api/frame?tick=${tick}`, {
    headers: { "X-AetherCut-Token": sessionToken },
  });
  if (!res.ok) return;
  drawQoiToCanvas(new Uint8Array(await res.arrayBuffer()));
  latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
  renderPinsForTick(tick);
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
      <div>${c.text}</div>
    `;
    card.addEventListener("click", () => requestFrame(c.tick));
    if (!c.resolved) {
      const resolveBtn = document.createElement("button");
      resolveBtn.className = "mini-btn";
      resolveBtn.textContent = "Abhaken";
      resolveBtn.style.marginTop = "6px";
      resolveBtn.addEventListener("click", async (ev) => {
        ev.stopPropagation();
        await fetchJson(`/api/comments/${c.id}/resolve`, { method: "POST" });
        await refreshState();
      });
      card.appendChild(resolveBtn);
    }
    commentsList.appendChild(card);
  });
}

// Switch right inspector tab
function switchRightTab(tab: string) {
  activeRightTab = tab;
  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((b) => {
    b.classList.toggle("active", b.dataset.tab === tab);
  });
  document.querySelectorAll(".inspector-panel").forEach((p) => p.classList.add("hidden"));
  document.getElementById(`tab-${tab}`)!.classList.remove("hidden");
  if (tab === "linter") void runLinter();
  if (tab === "scopes") void refreshScopes();
}

document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
  btn.addEventListener("click", () => switchRightTab(btn.dataset.tab!));
});

// Left dock tabs (Media Pool / Chapters)
document.querySelectorAll<HTMLButtonElement>("[data-left-tab]").forEach((btn) => {
  btn.addEventListener("click", () => {
    const t = btn.dataset.leftTab!;
    document.querySelectorAll("[data-left-tab]").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");
    document.getElementById("left-tab-media")!.classList.toggle("hidden", t !== "media");
    document.getElementById("left-tab-markers")!.classList.toggle("hidden", t !== "markers");
  });
});

// Bottom DaVinci Resolve Studio Page Switcher Bar
document.querySelectorAll<HTMLButtonElement>(".page-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const page = btn.dataset.page!;
    document.querySelectorAll(".page-btn").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");

    if (page === "media") {
      upperDeck.classList.remove("hide-left");
      setChromaLive(false);
      switchRightTab("video");
    } else if (page === "edit") {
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
    } else if (page === "qc") {
      upperDeck.classList.remove("hide-left");
      setChromaLive(false);
      switchRightTab("linter");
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
});

// Timeline scrubbing (Ruler + Lanes click & drag)
timecodeRuler.addEventListener("pointerdown", (e) => {
  isDraggingTimeline = true;
  scrubFromTimelinePointer(e.clientX);
});
tracksContainer.addEventListener("pointerdown", (e) => {
  if ((e.target as HTMLElement).closest(".nle-clip")) return;
  isDraggingTimeline = true;
  scrubFromTimelinePointer(e.clientX);
});
window.addEventListener("pointermove", (e) => {
  if (isDraggingTimeline) scrubFromTimelinePointer(e.clientX);
});
window.addEventListener("pointerup", () => {
  isDraggingTimeline = false;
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
});

// Transport controls
scrubber.addEventListener("input", () => requestFrame(Number(scrubber.value)));
document.getElementById("btn-start")!.addEventListener("click", () => requestFrame(0));
document.getElementById("btn-end")!.addEventListener("click", () => requestFrame(summary?.duration_ticks ?? 0));
document.getElementById("btn-prev")!.addEventListener("click", () => requestFrame(currentTick - ticksPerFrame()));
document.getElementById("btn-next")!.addEventListener("click", () => requestFrame(currentTick + ticksPerFrame()));
document.getElementById("btn-refresh")!.addEventListener("click", () => void refreshState());
document.getElementById("btn-run-lint")!.addEventListener("click", () => void runLinter());
document.getElementById("btn-refresh-scopes")!.addEventListener("click", () => void refreshScopes());

btnLoop.addEventListener("click", () => {
  loopPlayback = btnLoop.classList.toggle("active");
});

branchSelect.addEventListener("change", async () => {
  await fetchJson("/api/branch/checkout", {
    method: "POST",
    body: JSON.stringify({ name: branchSelect.value }),
  });
  await refreshState();
});

function togglePlay() {
  playing = !playing;
  btnPlay.classList.toggle("playing", playing);
  iconPlay.classList.toggle("hidden", playing);
  iconPause.classList.toggle("hidden", !playing);
  if (playing) {
    playTimer = window.setInterval(() => {
      const next = currentTick + ticksPerFrame();
      if (summary && next >= summary.duration_ticks) {
        if (loopPlayback) requestFrame(0);
        else togglePlay();
      } else {
        requestFrame(next);
      }
    }, 66);
  } else if (playTimer !== null) {
    clearInterval(playTimer);
    playTimer = null;
  }
}

btnPlay.addEventListener("click", togglePlay);

window.addEventListener("keydown", (e) => {
  if (document.activeElement === commentInput) return;
  if (e.code === "Space" || e.key === "k" || e.key === "K") {
    e.preventDefault();
    togglePlay();
  } else if (e.key === "ArrowLeft" || e.key === "j" || e.key === "J") {
    requestFrame(currentTick - ticksPerFrame());
  } else if (e.key === "ArrowRight" || e.key === "l" || e.key === "L") {
    requestFrame(currentTick + ticksPerFrame());
  } else if (e.key === "Home") {
    requestFrame(0);
  } else if (e.key === "End") {
    requestFrame(summary?.duration_ticks ?? 0);
  }
});

updateSliderLabels();
void bootstrap();
