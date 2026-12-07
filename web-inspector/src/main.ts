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
  renderTimelineMinimap();
  renderComments();
  requestFrame(currentTick);
}

function connectWebSocket() {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws`);
  ws.binaryType = "arraybuffer";

  ws.onopen = () => {
    // Authenticate via first handshake frame (never expose session token in URL!)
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

    // Binary frame: 20-byte header [tick: u64 LE][width: u32 LE][height: u32 LE][fmt: u32 LE] + QOI bytes
    const buf = ev.data as ArrayBuffer;
    if (buf.byteLength < 20) return;
    const hdr = new DataView(buf, 0, 20);
    const tick = Number(hdr.getBigUint64(0, true));
    const qoiBytes = new Uint8Array(buf, 20);
    const decoded = decodeQoi(qoiBytes);

    if (canvas.width !== decoded.width || canvas.height !== decoded.height) {
      canvas.width = decoded.width;
      canvas.height = decoded.height;
    }
    const imgData = new ImageData(new Uint8ClampedArray(decoded.rgba), decoded.width, decoded.height);
    ctx.putImageData(imgData, 0, 0);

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
  const qoiBytes = new Uint8Array(await res.arrayBuffer());
  const decoded = decodeQoi(qoiBytes);
  if (canvas.width !== decoded.width || canvas.height !== decoded.height) {
    canvas.width = decoded.width;
    canvas.height = decoded.height;
  }
  ctx.putImageData(new ImageData(new Uint8ClampedArray(decoded.rgba), decoded.width, decoded.height), 0, 0);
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
    }, 66); // ~15 fps live preview scrubbing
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

void bootstrap();
