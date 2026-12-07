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

const canvas = document.getElementById("preview-canvas") as HTMLCanvasElement;
const ctx = canvas.getContext("2d")!;
const scrubber = document.getElementById("scrubber") as HTMLInputElement;
const tcDisplay = document.getElementById("timecode-display")!;
const durDisplay = document.getElementById("duration-display")!;
const latencyBadge = document.getElementById("latency-badge")!;
const wsStatus = document.getElementById("ws-status")!;
const projectNameEl = document.getElementById("project-name")!;
const revDisplay = document.getElementById("rev-display")!;
const branchSelect = document.getElementById("branch-select") as HTMLSelectElement;
const safezoneToggle = document.getElementById("safezone-toggle") as HTMLInputElement;
const safezoneOverlay = document.getElementById("safezone-overlay")!;
const pinLayer = document.getElementById("pin-layer")!;
const tracksContainer = document.getElementById("tracks-container")!;
const commentsList = document.getElementById("comments-list")!;
const composer = document.getElementById("comment-composer")!;
const composerMeta = document.getElementById("composer-meta")!;
const commentInput = document.getElementById("comment-input") as HTMLTextAreaElement;

// Phase 3 Chroma & Linter elements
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

let summary: ProjectSummary | null = null;
let comments: ReviewComment[] = [];
let sessionToken = "";
let currentTick = 0;
let playing = false;
let playTimer: number | null = null;
let ws: WebSocket | null = null;
let wsReady = false;
let lastRequestStart = 0;
let pendingPin: { tick: number; x: number; y: number } | null = null;

let chromaViewMode = "four_up";
let chromaKeyColor: [number, number, number] = [0.06, 0.72, 0.08];
let chromaUseIbk = true;
let chromaPreviewInFlight = false;
let chromaPreviewDirty = false;

function formatTc(tick: number): string {
  const fps = summary ? summary.fps[0] / summary.fps[1] : 30;
  const totalSec = Math.max(0, tick / TICKS_PER_SEC);
  const totalFrames = Math.floor(totalSec * fps);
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
  await refreshState();
  connectWebSocket();
}

async function refreshState() {
  summary = await fetchJson<ProjectSummary>("/api/summary");
  comments = await fetchJson<ReviewComment[]>("/api/comments");

  projectNameEl.textContent = summary.name;
  revDisplay.textContent = `Rev ${summary.revision_id}`;
  durDisplay.textContent = formatTc(summary.duration_ticks);
  scrubber.max = String(Math.max(1, summary.duration_ticks));
  populateChromaClips();
  renderTimelineMinimap();
  renderComments();
  void runLinter();
  requestFrame(currentTick);
}

function populateChromaClips() {
  if (!summary) return;
  const prev = chromaClipSelect.value;
  chromaClipSelect.innerHTML = "";
  for (const track of summary.tracks) {
    if (track.kind === "audio") continue;
    for (const clip of track.clips) {
      const opt = document.createElement("option");
      opt.value = `${clip.id}::${clip.asset_id}`;
      opt.textContent = `${clip.id} (${clip.asset_id})`;
      chromaClipSelect.appendChild(opt);
    }
  }
  if (prev) chromaClipSelect.value = prev;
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
        document.getElementById("m-bg-noise")!.textContent = `${m.bg_residual_alpha_pct.toFixed(2)}%`;
        document.getElementById("m-fg-holes")!.textContent = `${m.fg_core_hole_pct.toFixed(2)}%`;
        document.getElementById("m-edge-spill")!.textContent = m.edge_spill_score.toFixed(3);
        document.getElementById("m-fg-cov")!.textContent = `${m.fg_coverage_pct.toFixed(1)}%`;
      }
      const qoiBytes = new Uint8Array(await res.arrayBuffer());
      drawQoiToCanvas(qoiBytes);
      latencyBadge.textContent = `${(performance.now() - lastRequestStart).toFixed(1)} ms`;
    }
  } finally {
    chromaPreviewInFlight = false;
    if (chromaPreviewDirty) {
      void requestChromaPreview();
    }
  }
}

async function commitChromaParams() {
  const target = getSelectedChromaTarget();
  if (!target) return;
  chromaCommitStatus.textContent = "Speichere atomaren OCC-Patch...";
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
    revDisplay.textContent = `Rev ${summary.revision_id}`;
  } catch (err) {
    chromaCommitStatus.textContent = `Fehler: ${String(err)}`;
  }
}

async function runLinter() {
  try {
    const report = await fetchJson<LintReport>("/api/lint");
    const infoCount = report.issues.filter((i) => i.severity === "info").length;
    lintCountEl.textContent = String(report.issues.length);
    lintSummaryEl.innerHTML = `
      <div>Status: <strong>${report.passed ? "PASS" : "FEHLER"}</strong></div>
      <div>Errors: <strong>${report.error_count}</strong></div>
      <div>Warnings: <strong>${report.warning_count}</strong></div>
      <div>Infos: <strong>${infoCount}</strong></div>
    `;
    lintListEl.innerHTML = "";
    for (const iss of report.issues) {
      const card = document.createElement("div");
      card.className = `comment-card sev-${iss.severity}`;
      const tc = iss.tick !== null ? formatTc(iss.tick) : "Projekt";
      card.innerHTML = `
        <div class="comment-top">
          <span>${iss.code}</span>
          <span>${tc}</span>
        </div>
        <div>${iss.message}</div>
        ${iss.suggested_fix_tool ? `<div class="muted" style="margin-top:4px">Tool: ${iss.suggested_fix_tool}</div>` : ""}
      `;
      if (iss.tick !== null) {
        card.addEventListener("click", () => requestFrame(iss.tick!));
      }
      lintListEl.appendChild(card);
    }
  } catch {
    lintSummaryEl.textContent = "Linter nicht verfügbar.";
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
        wsStatus.textContent = "WS verbunden";
        wsStatus.className = "pill ok";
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

    const ms = performance.now() - lastRequestStart;
    latencyBadge.textContent = `${ms.toFixed(1)} ms`;
    tcDisplay.textContent = formatTc(tick);
    renderPinsForTick(tick);
  };

  ws.onclose = () => {
    wsReady = false;
    wsStatus.textContent = "WS getrennt";
    wsStatus.className = "pill warn";
  };
}

function requestFrame(tick: number) {
  currentTick = Math.max(0, Math.min(tick, summary?.duration_ticks ?? tick));
  scrubber.value = String(currentTick);
  tcDisplay.textContent = formatTc(currentTick);
  lastRequestStart = performance.now();

  if (chromaActiveToggle.checked) {
    void requestChromaPreview();
    return;
  }

  if (ws && wsReady && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "seek", tick: currentTick }));
  } else {
    void fetchFrameHttp(currentTick);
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

function renderTimelineMinimap() {
  tracksContainer.innerHTML = "";
  if (!summary) return;
  const totalSec = Math.max(0.1, summary.duration_sec);

  for (const track of summary.tracks) {
    const row = document.createElement("div");
    row.className = "track-row";
    const lbl = document.createElement("span");
    lbl.className = "track-label";
    lbl.textContent = `${track.name} (${track.kind})`;
    row.appendChild(lbl);

    for (const clip of track.clips) {
      const bar = document.createElement("div");
      bar.className = `clip-bar ${track.kind === "audio" ? "audio" : ""}`;
      bar.style.left = `${(clip.start_sec / totalSec) * 100}%`;
      bar.style.width = `${Math.max(1, (clip.duration_sec / totalSec) * 100)}%`;
      bar.textContent = clip.j_cut_ms < 0 ? `${clip.id} [J:${clip.j_cut_ms}ms]` : clip.id;
      row.appendChild(bar);
    }

    row.addEventListener("click", (e) => {
      const rect = row.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      requestFrame(Math.round(ratio * summary!.duration_ticks));
    });
    tracksContainer.appendChild(row);
  }
}

function renderPinsForTick(tick: number) {
  pinLayer.innerHTML = "";
  const tol = ticksPerFrame() * 3;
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
  comments.forEach((c, idx) => {
    const card = document.createElement("div");
    card.className = `comment-card ${c.resolved ? "resolved" : ""}`;
    card.innerHTML = `
      <div class="comment-top">
        <span>#${idx + 1} @ ${formatTc(c.tick)} (${Math.round(c.x_norm * 100)}%, ${Math.round(c.y_norm * 100)}%)</span>
        <span>${c.resolved ? "Erledigt" : "Offen"}</span>
      </div>
      <div>${c.text}</div>
    `;
    card.addEventListener("click", () => requestFrame(c.tick));
    if (!c.resolved) {
      const resolveBtn = document.createElement("button");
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

// Sidebar tab switcher
document.querySelectorAll<HTMLButtonElement>(".tab-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const target = btn.dataset.tab!;
    document.querySelectorAll(".tab-btn").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");
    document.querySelectorAll(".tab-panel").forEach((p) => p.classList.add("hidden"));
    document.getElementById(`tab-${target}`)!.classList.remove("hidden");
    if (target === "linter") void runLinter();
  });
});

// Chroma view-mode toggle buttons
document.querySelectorAll<HTMLButtonElement>(".vm-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    chromaViewMode = btn.dataset.vm!;
    document.querySelectorAll(".vm-btn").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");
    chromaActiveToggle.checked = true;
    void requestChromaPreview();
  });
});

// Coalesced Live-Chroma-Sliders: `input` -> 60 Hz GPU preview, `change` -> 1 atomic OCC patch
const chromaSliders = [slClipBlack, slClipWhite, slDespill, slChoke, slLightWrap, slShadow];
for (const sl of chromaSliders) {
  sl.addEventListener("input", () => {
    updateSliderLabels();
    chromaActiveToggle.checked = true;
    void requestChromaPreview();
  });
  sl.addEventListener("change", () => {
    void commitChromaParams();
  });
}

chromaActiveToggle.addEventListener("change", () => {
  requestFrame(currentTick);
});

document.getElementById("btn-chroma-prescan")!.addEventListener("click", async () => {
  const target = getSelectedChromaTarget();
  if (!target) return;
  const scan = await fetchJson<{
    suggested_params: ChromaKeyParams;
    recommend_ibk: boolean;
  }>("/api/chroma/prescan", {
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
  chromaActiveToggle.checked = true;
  await requestChromaPreview();
  await commitChromaParams();
});

document.getElementById("btn-run-lint")!.addEventListener("click", () => void runLinter());

// Spatial click comment directly on video canvas
canvas.addEventListener("click", (e) => {
  const rect = canvas.getBoundingClientRect();
  const x = (e.clientX - rect.left) / rect.width;
  const y = (e.clientY - rect.top) / rect.height;
  pendingPin = { tick: currentTick, x, y };
  composerMeta.textContent = `Neuer Pin @ ${formatTc(currentTick)} (${Math.round(x * 100)}%, ${Math.round(y * 100)}%)`;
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

scrubber.addEventListener("input", () => requestFrame(Number(scrubber.value)));
document.getElementById("btn-prev")!.addEventListener("click", () => requestFrame(currentTick - ticksPerFrame()));
document.getElementById("btn-next")!.addEventListener("click", () => requestFrame(currentTick + ticksPerFrame()));
document.getElementById("btn-refresh")!.addEventListener("click", () => void refreshState());
safezoneToggle.addEventListener("change", () => {
  safezoneOverlay.classList.toggle("hidden", !safezoneToggle.checked);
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
  const btn = document.getElementById("btn-play")!;
  btn.textContent = playing ? "⏸ Pause" : "▶ Play";
  if (playing) {
    playTimer = window.setInterval(() => {
      const next = currentTick + ticksPerFrame();
      if (summary && next >= summary.duration_ticks) {
        togglePlay();
      } else {
        requestFrame(next);
      }
    }, 66);
  } else if (playTimer !== null) {
    clearInterval(playTimer);
    playTimer = null;
  }
}

document.getElementById("btn-play")!.addEventListener("click", togglePlay);

window.addEventListener("keydown", (e) => {
  if (document.activeElement === commentInput) return;
  if (e.code === "Space" || e.key === "k" || e.key === "K") {
    e.preventDefault();
    togglePlay();
  } else if (e.key === "ArrowLeft" || e.key === "j" || e.key === "J") {
    requestFrame(currentTick - ticksPerFrame());
  } else if (e.key === "ArrowRight" || e.key === "l" || e.key === "L") {
    requestFrame(currentTick + ticksPerFrame());
  }
});

updateSliderLabels();
void bootstrap();
