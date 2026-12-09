/**
 * AetherCut Studio — Visueller Keyframe-Kurven-Editor (Bezier & Spring Spline Editor)
 *
 * Unterstützt alle animierbaren Clip-Kanäle:
 *   pos_x, pos_y, scale_x, scale_y, rotation_deg, opacity, gain_db
 *
 * Exakte deterministische Auswertung identisch zu `crates/aethercut-ir/src/anim.rs`:
 *   - Hold, Linear, CubicBezier(x1, y1, x2, y2), Spring(mass, stiffness, damping)
 * Interaktiver Canvas mit:
 *   - Ziehbaren Keyframe-Diamonds (Zeit + Wert)
 *   - Ziehbaren Bezier-Tangenten-Handles (x1, y1, x2, y2 inkl. Overshoot)
 *   - Live-Spring-Physik-Vorschau & 1-Klick-Motion-/Easing-Presets
 *   - Synchroner Playhead-Linie inkl. Direkt-Scrubbing
 */

export const TICKS_PER_SEC = 7_056_000_000;
export const TICKS_PER_MS = 7_056_000;

export type KfInterpolation =
  | { mode: "hold" }
  | { mode: "linear" }
  | { mode: "cubic_bezier"; x1: number; y1: number; x2: number; y2: number }
  | { mode: "spring"; mass: number; stiffness: number; damping: number };

export interface ScalarKeyframe {
  tick: number;
  value: number;
  interpolation: KfInterpolation;
}

export type KfChannelId =
  | "pos_x"
  | "pos_y"
  | "scale_x"
  | "scale_y"
  | "rotation_deg"
  | "opacity"
  | "gain_db";

export interface KfClipLike {
  id: string;
  timeline_start: number;
  duration: number;
  transform: {
    position: unknown;
    scale: unknown;
    rotation_deg?: unknown;
    opacity: unknown;
  };
  audio?: {
    gain_db: unknown;
  } | null;
}

interface ChannelMeta {
  id: KfChannelId;
  label: string;
  shortLabel: string;
  unit: string;
  color: string;
  defaultVal: number;
  minVal: number;
  maxVal: number;
  viewMin: number;
  viewMax: number;
  displayScale: number; // e.g. 100 for opacity (%)
  decimals: number;
  step: number;
}

export const KF_CHANNELS: ChannelMeta[] = [
  {
    id: "pos_x",
    label: "Position X",
    shortLabel: "Pos X",
    unit: "px",
    color: "#ef4444",
    defaultVal: 0,
    minVal: -4000,
    maxVal: 4000,
    viewMin: -400,
    viewMax: 400,
    displayScale: 1,
    decimals: 1,
    step: 5,
  },
  {
    id: "pos_y",
    label: "Position Y",
    shortLabel: "Pos Y",
    unit: "px",
    color: "#22c55e",
    defaultVal: 0,
    minVal: -4000,
    maxVal: 4000,
    viewMin: -300,
    viewMax: 300,
    displayScale: 1,
    decimals: 1,
    step: 5,
  },
  {
    id: "scale_x",
    label: "Zoom X",
    shortLabel: "Zoom X",
    unit: "×",
    color: "#3b82f6",
    defaultVal: 1,
    minVal: 0.05,
    maxVal: 8.0,
    viewMin: 0.4,
    viewMax: 2.0,
    displayScale: 1,
    decimals: 3,
    step: 0.05,
  },
  {
    id: "scale_y",
    label: "Zoom Y",
    shortLabel: "Zoom Y",
    unit: "×",
    color: "#06b6d4",
    defaultVal: 1,
    minVal: 0.05,
    maxVal: 8.0,
    viewMin: 0.4,
    viewMax: 2.0,
    displayScale: 1,
    decimals: 3,
    step: 0.05,
  },
  {
    id: "rotation_deg",
    label: "Rotation",
    shortLabel: "Rot",
    unit: "°",
    color: "#f59e0b",
    defaultVal: 0,
    minVal: -1080,
    maxVal: 1080,
    viewMin: -90,
    viewMax: 90,
    displayScale: 1,
    decimals: 1,
    step: 1,
  },
  {
    id: "opacity",
    label: "Opacity",
    shortLabel: "Opacity",
    unit: "%",
    color: "#e879f9",
    defaultVal: 1,
    minVal: 0,
    maxVal: 1,
    viewMin: -0.05,
    viewMax: 1.05,
    displayScale: 100,
    decimals: 0,
    step: 5,
  },
  {
    id: "gain_db",
    label: "Audio Gain",
    shortLabel: "Gain dB",
    unit: "dB",
    color: "#38bdf8",
    defaultVal: 0,
    minVal: -48,
    maxVal: 18,
    viewMin: -36,
    viewMax: 12,
    displayScale: 1,
    decimals: 1,
    step: 0.5,
  },
];

function getChannelMeta(id: KfChannelId): ChannelMeta {
  return KF_CHANNELS.find((c) => c.id === id) ?? KF_CHANNELS[0];
}

// =========================================================================
// DETERMINISTIC CURVE MATH (mirrors crates/aethercut-ir/src/anim.rs 1:1)
// =========================================================================

export function evalCubicBezier(x: number, x1: number, y1: number, x2: number, y2: number): number {
  const xc = Math.max(0, Math.min(1, x));
  const sampleX = (t: number) => (3 * (1 - t) * (1 - t) * x1 + 3 * (1 - t) * t * x2 + t * t) * t;
  const sampleDx = (t: number) =>
    3 * (1 - t) * (1 - t) * x1 + 6 * (1 - t) * t * (x2 - x1) + 3 * t * t * (1 - x2);
  const sampleY = (t: number) => (3 * (1 - t) * (1 - t) * y1 + 3 * (1 - t) * t * y2 + t * t) * t;

  let t = xc;
  for (let i = 0; i < 8; i++) {
    const err = sampleX(t) - xc;
    if (Math.abs(err) < 1e-7) break;
    const d = sampleDx(t);
    if (Math.abs(d) < 1e-7) break;
    t = Math.max(0, Math.min(1, t - err / d));
  }
  return sampleY(t);
}

export function evalSpring(elapsedSec: number, mass: number, stiffness: number, damping: number): number {
  const t = Math.max(0, elapsedSec);
  const m = Math.max(1e-4, mass);
  const k = Math.max(1e-4, stiffness);
  const c = Math.max(0, damping);
  const w0 = Math.sqrt(k / m);
  const zeta = c / (2 * Math.sqrt(k * m));

  if (zeta < 1.0) {
    const wd = w0 * Math.sqrt(1 - zeta * zeta);
    const decay = Math.exp(-zeta * w0 * t);
    return 1 - decay * (Math.cos(wd * t) + ((zeta * w0) / wd) * Math.sin(wd * t));
  } else if (Math.abs(zeta - 1.0) < 1e-6) {
    const decay = Math.exp(-w0 * t);
    return 1 - decay * (1 + w0 * t);
  } else {
    const r = Math.sqrt(zeta * zeta - 1);
    const s1 = -w0 * (zeta - r);
    const s2 = -w0 * (zeta + r);
    const c1 = s2 / (s2 - s1);
    const c2 = -s1 / (s2 - s1);
    return 1 - (c1 * Math.exp(s1 * t) + c2 * Math.exp(s2 * t));
  }
}

export function evaluateScalarKeyframes(
  keyframes: ScalarKeyframe[],
  staticFallback: number,
  tick: number,
): number {
  if (keyframes.length === 0) return staticFallback;
  if (keyframes.length === 1 || tick <= keyframes[0].tick) return keyframes[0].value;
  const last = keyframes[keyframes.length - 1];
  if (tick >= last.tick) return last.value;

  for (let i = 0; i < keyframes.length - 1; i++) {
    const a = keyframes[i];
    const b = keyframes[i + 1];
    if (tick >= a.tick && tick <= b.tick) {
      const span = Math.max(1, b.tick - a.tick);
      const u = (tick - a.tick) / span;
      let eased = u;
      const interp = a.interpolation ?? { mode: "linear" };
      if (interp.mode === "hold") {
        eased = 0;
      } else if (interp.mode === "cubic_bezier") {
        eased = evalCubicBezier(u, interp.x1, interp.y1, interp.x2, interp.y2);
      } else if (interp.mode === "spring") {
        const elapsed = (tick - a.tick) / TICKS_PER_SEC;
        eased = evalSpring(elapsed, interp.mass, interp.stiffness, interp.damping);
      }
      return a.value + (b.value - a.value) * eased;
    }
  }
  return last.value;
}

function normalizeInterp(raw: unknown): KfInterpolation {
  if (raw && typeof raw === "object" && "mode" in (raw as Record<string, unknown>)) {
    const o = raw as Record<string, unknown>;
    if (o.mode === "hold") return { mode: "hold" };
    if (o.mode === "cubic_bezier") {
      return {
        mode: "cubic_bezier",
        x1: Number(o.x1 ?? 0.42),
        y1: Number(o.y1 ?? 0.0),
        x2: Number(o.x2 ?? 0.58),
        y2: Number(o.y2 ?? 1.0),
      };
    }
    if (o.mode === "spring") {
      return {
        mode: "spring",
        mass: Number(o.mass ?? 1.0),
        stiffness: Number(o.stiffness ?? 180.0),
        damping: Number(o.damping ?? 14.0),
      };
    }
  }
  return { mode: "linear" };
}

export function extractChannelData(
  clip: KfClipLike,
  channel: KfChannelId,
): { keyframed: boolean; staticValue: number; keyframes: ScalarKeyframe[] } {
  const meta = getChannelMeta(channel);

  const readVec = (anim: unknown, axis: 0 | 1) => {
    if (Array.isArray(anim) && anim.length >= 2) {
      return { keyframed: false, staticValue: Number(anim[axis]) || 0, keyframes: [] as ScalarKeyframe[] };
    }
    if (anim && typeof anim === "object" && "keyframes" in (anim as Record<string, unknown>)) {
      const arr = (anim as { keyframes: Array<{ tick: number; value: number[]; interpolation?: unknown }> }).keyframes;
      if (arr.length > 0) {
        const kfs: ScalarKeyframe[] = arr
          .map((k) => ({
            tick: Math.max(0, Math.round(Number(k.tick) || 0)),
            value: Array.isArray(k.value) ? Number(k.value[axis]) || 0 : meta.defaultVal,
            interpolation: normalizeInterp(k.interpolation),
          }))
          .sort((a, b) => a.tick - b.tick);
        return { keyframed: true, staticValue: kfs[0].value, keyframes: kfs };
      }
    }
    return { keyframed: false, staticValue: meta.defaultVal, keyframes: [] as ScalarKeyframe[] };
  };

  const readScalar = (anim: unknown) => {
    if (typeof anim === "number") {
      return { keyframed: false, staticValue: anim, keyframes: [] as ScalarKeyframe[] };
    }
    if (anim && typeof anim === "object" && "keyframes" in (anim as Record<string, unknown>)) {
      const arr = (anim as { keyframes: Array<{ tick: number; value: number; interpolation?: unknown }> }).keyframes;
      if (arr.length > 0) {
        const kfs: ScalarKeyframe[] = arr
          .map((k) => ({
            tick: Math.max(0, Math.round(Number(k.tick) || 0)),
            value: Number(k.value) || 0,
            interpolation: normalizeInterp(k.interpolation),
          }))
          .sort((a, b) => a.tick - b.tick);
        return { keyframed: true, staticValue: kfs[0].value, keyframes: kfs };
      }
    }
    return { keyframed: false, staticValue: meta.defaultVal, keyframes: [] as ScalarKeyframe[] };
  };

  switch (channel) {
    case "pos_x":
      return readVec(clip.transform.position, 0);
    case "pos_y":
      return readVec(clip.transform.position, 1);
    case "scale_x":
      return readVec(clip.transform.scale, 0);
    case "scale_y":
      return readVec(clip.transform.scale, 1);
    case "rotation_deg":
      return readScalar(clip.transform.rotation_deg);
    case "opacity":
      return readScalar(clip.transform.opacity);
    case "gain_db":
      return readScalar(clip.audio?.gain_db);
  }
}

/** Collect all unique clip-local keyframe ticks across all animated channels of a clip (for Timeline diamonds). */
export function collectClipKeyframeTicks(clip: KfClipLike): number[] {
  const ticks = new Set<number>();
  for (const ch of KF_CHANNELS) {
    const d = extractChannelData(clip, ch.id);
    if (d.keyframed) {
      for (const kf of d.keyframes) ticks.add(kf.tick);
    }
  }
  return Array.from(ticks).sort((a, b) => a - b);
}

// =========================================================================
// KEYFRAME CURVE EDITOR CONTROLLER
// =========================================================================

export interface KeyframeEditorCallbacks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  getPlayheadTick: () => number;
  seekPlayhead: (tick: number) => void;
  openKeyframesTab: () => void;
  setStatusHint: (msg: string) => void;
}

export interface KeyframeEditorController {
  syncClip: (clip: KfClipLike | null, isAudioTrack: boolean) => void;
  updatePlayhead: (globalTick: number) => void;
  focusChannel: (channel: KfChannelId) => void;
  toggleKeyframeAtPlayhead: (channel: KfChannelId) => Promise<void>;
}

const EASING_PRESETS: Array<{ id: string; label: string; interp: KfInterpolation }> = [
  { id: "linear", label: "Linear", interp: { mode: "linear" } },
  { id: "hold", label: "Hold", interp: { mode: "hold" } },
  { id: "ease_in_out", label: "Ease In-Out", interp: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 } },
  { id: "ease_out", label: "Ease Out", interp: { mode: "cubic_bezier", x1: 0.16, y1: 1.0, x2: 0.3, y2: 1.0 } },
  { id: "ease_in", label: "Ease In", interp: { mode: "cubic_bezier", x1: 0.7, y1: 0.0, x2: 0.84, y2: 0.0 } },
  { id: "back_out", label: "Overshoot", interp: { mode: "cubic_bezier", x1: 0.34, y1: 1.45, x2: 0.64, y2: 1.0 } },
  { id: "spring_snappy", label: "Spring Snappy", interp: { mode: "spring", mass: 1.0, stiffness: 260, damping: 22 } },
  { id: "spring_bouncy", label: "Spring Bouncy", interp: { mode: "spring", mass: 1.0, stiffness: 180, damping: 10 } },
];

export function initKeyframeEditor(cb: KeyframeEditorCallbacks): KeyframeEditorController {
  const emptyHint = document.getElementById("kf-empty-hint") as HTMLElement;
  const bodyEl = document.getElementById("kf-editor-body") as HTMLElement;
  const clipBadge = document.getElementById("kf-clip-badge") as HTMLElement;
  const channelStrip = document.getElementById("kf-channel-strip") as HTMLElement;
  const canvas = document.getElementById("kf-curve-canvas") as HTMLCanvasElement;
  const ctx = canvas.getContext("2d")!;

  const btnAdd = document.getElementById("btn-kf-add") as HTMLButtonElement;
  const btnDel = document.getElementById("btn-kf-del") as HTMLButtonElement;
  const btnPrev = document.getElementById("btn-kf-prev") as HTMLButtonElement;
  const btnNext = document.getElementById("btn-kf-next") as HTMLButtonElement;
  const btnClear = document.getElementById("btn-kf-clear") as HTMLButtonElement;
  const btnFit = document.getElementById("btn-kf-fit") as HTMLButtonElement;

  const selInterp = document.getElementById("kf-interp-mode") as HTMLSelectElement;
  const inKfTime = document.getElementById("kf-sel-time") as HTMLInputElement;
  const inKfVal = document.getElementById("kf-sel-val") as HTMLInputElement;
  const kfValUnit = document.getElementById("kf-sel-unit") as HTMLElement;

  const bezierBox = document.getElementById("kf-bezier-box") as HTMLElement;
  const bezReadout = document.getElementById("kf-bezier-readout") as HTMLElement;
  const springBox = document.getElementById("kf-spring-box") as HTMLElement;
  const slMass = document.getElementById("sl-kf-mass") as HTMLInputElement;
  const slStiff = document.getElementById("sl-kf-stiff") as HTMLInputElement;
  const slDamp = document.getElementById("sl-kf-damp") as HTMLInputElement;
  const valMass = document.getElementById("val-kf-mass") as HTMLElement;
  const valStiff = document.getElementById("val-kf-stiff") as HTMLElement;
  const valDamp = document.getElementById("val-kf-damp") as HTMLElement;

  const easingBar = document.getElementById("kf-easing-presets") as HTMLElement;
  const motionBar = document.getElementById("kf-motion-presets") as HTMLElement;
  const kfListEl = document.getElementById("kf-points-list") as HTMLElement;
  const kfStatusEl = document.getElementById("kf-status-hint") as HTMLElement;

  let activeClip: KfClipLike | null = null;
  let activeIsAudio = false;
  let activeChannel: KfChannelId = "scale_x";
  let keyframes: ScalarKeyframe[] = [];
  let staticVal = 1.0;
  let selectedIdx = -1;
  let globalPlayheadTick = 0;

  // Dynamic Y view bounds (auto-fitted or manual)
  let viewMinY = 0.4;
  let viewMaxY = 2.0;

  // Canvas layout padding
  const PAD = { left: 46, right: 16, top: 20, bottom: 26 };

  // Pointer drag state
  type DragMode =
    | null
    | { kind: "kf"; idx: number }
    | { kind: "handle1"; segIdx: number }
    | { kind: "handle2"; segIdx: number }
    | { kind: "playhead" };
  let dragMode: DragMode = null;

  function clipLocalTick(globalTick: number): number {
    if (!activeClip) return 0;
    return Math.max(0, Math.min(activeClip.duration, globalTick - activeClip.timeline_start));
  }

  function autoFitY() {
    const meta = getChannelMeta(activeChannel);
    let lo = meta.viewMin;
    let hi = meta.viewMax;
    if (keyframes.length > 0) {
      let dMin = keyframes[0].value;
      let dMax = keyframes[0].value;
      for (const kf of keyframes) {
        dMin = Math.min(dMin, kf.value);
        dMax = Math.max(dMax, kf.value);
      }
      // Sample curve to capture Bezier/Spring overshoot
      const dur = Math.max(1, activeClip?.duration ?? TICKS_PER_SEC);
      for (let i = 0; i <= 80; i++) {
        const v = evaluateScalarKeyframes(keyframes, staticVal, (i / 80) * dur);
        dMin = Math.min(dMin, v);
        dMax = Math.max(dMax, v);
      }
      const span = Math.max(dMax - dMin, (meta.viewMax - meta.viewMin) * 0.25);
      lo = dMin - span * 0.22;
      hi = dMax + span * 0.22;
    } else {
      const span = (meta.viewMax - meta.viewMin) * 0.5;
      if (staticVal < lo || staticVal > hi) {
        lo = staticVal - span;
        hi = staticVal + span;
      }
    }
    if (activeChannel === "opacity") {
      lo = Math.min(-0.08, lo);
      hi = Math.max(1.08, hi);
    }
    viewMinY = lo;
    viewMaxY = hi;
  }

  function loadChannelFromClip() {
    if (!activeClip) {
      keyframes = [];
      selectedIdx = -1;
      return;
    }
    const data = extractChannelData(activeClip, activeChannel);
    staticVal = data.staticValue;
    keyframes = data.keyframes.map((k) => ({
      tick: k.tick,
      value: k.value,
      interpolation: { ...k.interpolation } as KfInterpolation,
    }));
    if (selectedIdx >= keyframes.length) {
      selectedIdx = keyframes.length - 1;
    } else if (selectedIdx < 0 && keyframes.length > 0) {
      selectedIdx = 0;
    }
    autoFitY();
    renderChannelPills();
    syncSelectedControls();
    renderPointsList();
    drawGraph();
  }

  function renderChannelPills() {
    channelStrip.innerHTML = "";
    for (const meta of KF_CHANNELS) {
      const disabled = activeIsAudio && meta.id !== "gain_db";
      const hasKf = activeClip ? extractChannelData(activeClip, meta.id).keyframed : false;
      const btn = document.createElement("button");
      btn.className = `kf-ch-pill ${activeChannel === meta.id ? "active" : ""} ${hasKf ? "has-kf" : ""}`;
      btn.disabled = disabled;
      btn.style.setProperty("--ch-color", meta.color);
      btn.innerHTML = `<span class="kf-ch-dot"></span><span>${meta.shortLabel}</span>${hasKf ? '<span class="kf-ch-dia">◆</span>' : ""}`;
      btn.addEventListener("click", () => {
        activeChannel = meta.id;
        selectedIdx = 0;
        loadChannelFromClip();
      });
      channelStrip.appendChild(btn);
    }
  }

  function syncSelectedControls() {
    const meta = getChannelMeta(activeChannel);
    const kf = selectedIdx >= 0 && selectedIdx < keyframes.length ? keyframes[selectedIdx] : null;
    const hasSel = kf !== null;

    btnDel.disabled = !hasSel;
    selInterp.disabled = !hasSel;
    inKfTime.disabled = !hasSel;
    inKfVal.disabled = !hasSel;
    kfValUnit.textContent = meta.unit;

    if (!kf) {
      inKfTime.value = (clipLocalTick(globalPlayheadTick) / TICKS_PER_SEC).toFixed(2);
      const curVal = evaluateScalarKeyframes(keyframes, staticVal, clipLocalTick(globalPlayheadTick));
      inKfVal.value = (curVal * meta.displayScale).toFixed(meta.decimals);
      bezierBox.classList.add("hidden");
      springBox.classList.add("hidden");
      return;
    }

    inKfTime.value = (kf.tick / TICKS_PER_SEC).toFixed(2);
    inKfVal.value = (kf.value * meta.displayScale).toFixed(meta.decimals);
    inKfVal.step = String(meta.step);
    selInterp.value = kf.interpolation.mode;

    if (kf.interpolation.mode === "cubic_bezier") {
      bezierBox.classList.remove("hidden");
      springBox.classList.add("hidden");
      const b = kf.interpolation;
      bezReadout.textContent = `cubic-bezier(${b.x1.toFixed(2)}, ${b.y1.toFixed(2)}, ${b.x2.toFixed(2)}, ${b.y2.toFixed(2)})`;
    } else if (kf.interpolation.mode === "spring") {
      bezierBox.classList.add("hidden");
      springBox.classList.remove("hidden");
      const s = kf.interpolation;
      slMass.value = String(s.mass);
      slStiff.value = String(s.stiffness);
      slDamp.value = String(s.damping);
      valMass.textContent = s.mass.toFixed(2);
      valStiff.textContent = String(Math.round(s.stiffness));
      valDamp.textContent = s.damping.toFixed(1);
    } else {
      bezierBox.classList.add("hidden");
      springBox.classList.add("hidden");
    }
  }

  function renderPointsList() {
    const meta = getChannelMeta(activeChannel);
    kfListEl.innerHTML = "";
    if (keyframes.length === 0) {
      kfListEl.innerHTML = `<div class="empty-hint">Statischer Wert (${(staticVal * meta.displayScale).toFixed(meta.decimals)} ${meta.unit}). Klicke <strong>+ KF</strong> oder doppelklicke in den Graph.</div>`;
      return;
    }
    keyframes.forEach((kf, idx) => {
      const row = document.createElement("div");
      row.className = `kf-pt-row ${idx === selectedIdx ? "active" : ""}`;
      const sec = (kf.tick / TICKS_PER_SEC).toFixed(2);
      const valStr = `${(kf.value * meta.displayScale).toFixed(meta.decimals)} ${meta.unit}`;
      const modeLbl =
        kf.interpolation.mode === "cubic_bezier"
          ? "Bezier"
          : kf.interpolation.mode === "spring"
            ? "Spring"
            : kf.interpolation.mode === "hold"
              ? "Hold"
              : "Linear";
      row.innerHTML = `
        <span class="kf-pt-dia">◆</span>
        <span class="mono kf-pt-t">${sec}s</span>
        <span class="mono kf-pt-v">${valStr}</span>
        <span class="kf-pt-m">${modeLbl}</span>
      `;
      row.addEventListener("click", () => {
        selectedIdx = idx;
        syncSelectedControls();
        renderPointsList();
        drawGraph();
        if (activeClip) {
          cb.seekPlayhead(activeClip.timeline_start + kf.tick);
        }
      });
      kfListEl.appendChild(row);
    });
  }

  // =========================================================================
  // COORDINATE MAPPING & CANVAS RENDERING
  // =========================================================================

  function getPlotRect() {
    const w = canvas.clientWidth || 320;
    const h = canvas.clientHeight || 200;
    return {
      w,
      h,
      plotW: Math.max(40, w - PAD.left - PAD.right),
      plotH: Math.max(40, h - PAD.top - PAD.bottom),
    };
  }

  function tickToX(tick: number): number {
    const dur = Math.max(1, activeClip?.duration ?? TICKS_PER_SEC);
    const { plotW } = getPlotRect();
    return PAD.left + Math.max(0, Math.min(1, tick / dur)) * plotW;
  }

  function xToTick(x: number): number {
    const dur = Math.max(1, activeClip?.duration ?? TICKS_PER_SEC);
    const { plotW } = getPlotRect();
    const frac = Math.max(0, Math.min(1, (x - PAD.left) / plotW));
    return Math.round(frac * dur);
  }

  function valToY(val: number): number {
    const { plotH } = getPlotRect();
    const span = Math.max(1e-6, viewMaxY - viewMinY);
    const frac = (val - viewMinY) / span;
    return PAD.top + (1 - frac) * plotH;
  }

  function yToVal(y: number): number {
    const meta = getChannelMeta(activeChannel);
    const { plotH } = getPlotRect();
    const frac = 1 - (y - PAD.top) / plotH;
    const raw = viewMinY + frac * (viewMaxY - viewMinY);
    return Math.max(meta.minVal, Math.min(meta.maxVal, raw));
  }

  function bezierHandlePositions(segIdx: number): {
    h1x: number;
    h1y: number;
    h2x: number;
    h2y: number;
    ax: number;
    ay: number;
    bx: number;
    by: number;
  } | null {
    if (segIdx < 0 || segIdx >= keyframes.length - 1) return null;
    const a = keyframes[segIdx];
    const b = keyframes[segIdx + 1];
    if (a.interpolation.mode !== "cubic_bezier") return null;
    const ax = tickToX(a.tick);
    const ay = valToY(a.value);
    const bx = tickToX(b.tick);
    const by = valToY(b.value);
    const h1x = ax + (bx - ax) * a.interpolation.x1;
    const h1y = ay + (by - ay) * a.interpolation.y1;
    const h2x = ax + (bx - ax) * a.interpolation.x2;
    const h2y = ay + (by - ay) * a.interpolation.y2;
    return { h1x, h1y, h2x, h2y, ax, ay, bx, by };
  }

  function drawGraph() {
    const dpr = window.devicePixelRatio || 1;
    const { w, h, plotW, plotH } = getPlotRect();
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const meta = getChannelMeta(activeChannel);
    const dur = Math.max(1, activeClip?.duration ?? TICKS_PER_SEC);
    const durSec = dur / TICKS_PER_SEC;

    // Background
    ctx.fillStyle = "#111317";
    ctx.fillRect(0, 0, w, h);

    // Plot inner box
    ctx.fillStyle = "#161920";
    ctx.fillRect(PAD.left, PAD.top, plotW, plotH);

    // Horizontal Y grid & labels (5 steps)
    ctx.font = "10px 'JetBrains Mono', monospace";
    ctx.textAlign = "right";
    ctx.textBaseline = "middle";
    for (let i = 0; i <= 4; i++) {
      const frac = i / 4;
      const v = viewMinY + (1 - frac) * (viewMaxY - viewMinY);
      const y = PAD.top + frac * plotH;
      ctx.strokeStyle = Math.abs(v - meta.defaultVal) < (viewMaxY - viewMinY) * 0.04 ? "rgba(255,255,255,0.16)" : "rgba(255,255,255,0.06)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(PAD.left, y);
      ctx.lineTo(PAD.left + plotW, y);
      ctx.stroke();

      ctx.fillStyle = "#8a919e";
      const disp = (v * meta.displayScale).toFixed(meta.decimals === 3 ? 2 : meta.decimals);
      ctx.fillText(disp, PAD.left - 5, y);
    }

    // Default baseline reference (e.g. 0 dB or Scale 1.0)
    if (meta.defaultVal >= viewMinY && meta.defaultVal <= viewMaxY) {
      const y0 = valToY(meta.defaultVal);
      ctx.save();
      ctx.strokeStyle = "rgba(255,255,255,0.18)";
      ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.moveTo(PAD.left, y0);
      ctx.lineTo(PAD.left + plotW, y0);
      ctx.stroke();
      ctx.restore();
    }

    // Vertical time grid (5 steps)
    ctx.textAlign = "center";
    ctx.textBaseline = "top";
    for (let i = 0; i <= 4; i++) {
      const frac = i / 4;
      const x = PAD.left + frac * plotW;
      ctx.strokeStyle = "rgba(255,255,255,0.06)";
      ctx.beginPath();
      ctx.moveTo(x, PAD.top);
      ctx.lineTo(x, PAD.top + plotH);
      ctx.stroke();

      ctx.fillStyle = "#7c8492";
      ctx.fillText(`${(frac * durSec).toFixed(1)}s`, x, PAD.top + plotH + 6);
    }

    // Plot border
    ctx.strokeStyle = "#2b303b";
    ctx.strokeRect(PAD.left, PAD.top, plotW, plotH);

    // Clip region for curve drawing
    ctx.save();
    ctx.beginPath();
    ctx.rect(PAD.left, PAD.top - 8, plotW, plotH + 16);
    ctx.clip();

    // Evaluated curve polyline (200 samples for smooth Bezier & Spring overshoot)
    const steps = 200;
    ctx.beginPath();
    for (let i = 0; i <= steps; i++) {
      const t = (i / steps) * dur;
      const val = evaluateScalarKeyframes(keyframes, staticVal, t);
      const x = tickToX(t);
      const y = valToY(val);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = meta.color;
    ctx.lineWidth = 2.2;
    ctx.stroke();

    // Subtle shaded fill under curve
    ctx.lineTo(PAD.left + plotW, PAD.top + plotH);
    ctx.lineTo(PAD.left, PAD.top + plotH);
    ctx.closePath();
    ctx.fillStyle = `${meta.color}1e`;
    ctx.fill();

    // Bezier tangent handles for selected segment (or all bezier segments lightly)
    for (let i = 0; i < keyframes.length - 1; i++) {
      const hp = bezierHandlePositions(i);
      if (!hp) continue;
      const isActiveSeg = i === selectedIdx;
      ctx.save();
      ctx.strokeStyle = isActiveSeg ? "rgba(56, 189, 248, 0.85)" : "rgba(56, 189, 248, 0.28)";
      ctx.lineWidth = isActiveSeg ? 1.5 : 1;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(hp.ax, hp.ay);
      ctx.lineTo(hp.h1x, hp.h1y);
      ctx.moveTo(hp.bx, hp.by);
      ctx.lineTo(hp.h2x, hp.h2y);
      ctx.stroke();
      ctx.restore();

      if (isActiveSeg) {
        for (const [hx, hy, lbl] of [
          [hp.h1x, hp.h1y, "P1"],
          [hp.h2x, hp.h2y, "P2"],
        ] as const) {
          ctx.beginPath();
          ctx.arc(hx, hy, 5.5, 0, Math.PI * 2);
          ctx.fillStyle = "#0ea5e9";
          ctx.fill();
          ctx.strokeStyle = "#ffffff";
          ctx.lineWidth = 1.4;
          ctx.stroke();

          ctx.fillStyle = "#bae6fd";
          ctx.font = "9px 'JetBrains Mono', monospace";
          ctx.textAlign = "left";
          ctx.textBaseline = "bottom";
          ctx.fillText(lbl, hx + 7, hy - 2);
        }
      }
    }

    ctx.restore();

    // Local playhead vertical red line
    if (activeClip) {
      const lt = clipLocalTick(globalPlayheadTick);
      const px = tickToX(lt);
      ctx.strokeStyle = "#e0483e";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(px, PAD.top - 6);
      ctx.lineTo(px, PAD.top + plotH);
      ctx.stroke();

      // Playhead cap
      ctx.fillStyle = "#e0483e";
      ctx.beginPath();
      ctx.moveTo(px - 5, PAD.top - 10);
      ctx.lineTo(px + 5, PAD.top - 10);
      ctx.lineTo(px + 5, PAD.top - 4);
      ctx.lineTo(px, PAD.top);
      ctx.lineTo(px - 5, PAD.top - 4);
      ctx.closePath();
      ctx.fill();

      // Live value dot on playhead
      const liveVal = evaluateScalarKeyframes(keyframes, staticVal, lt);
      const ly = Math.max(PAD.top, Math.min(PAD.top + plotH, valToY(liveVal)));
      ctx.beginPath();
      ctx.arc(px, ly, 3.5, 0, Math.PI * 2);
      ctx.fillStyle = "#ffffff";
      ctx.fill();
      ctx.strokeStyle = "#e0483e";
      ctx.lineWidth = 1.2;
      ctx.stroke();
    }

    // Draw Keyframe Diamonds
    keyframes.forEach((kf, idx) => {
      const x = tickToX(kf.tick);
      const y = valToY(kf.value);
      const isSel = idx === selectedIdx;
      const r = isSel ? 7 : 5.5;
      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(Math.PI / 4);
      ctx.fillStyle = isSel ? "#f59e0b" : "#fbbf24";
      ctx.strokeStyle = isSel ? "#ffffff" : "#111317";
      ctx.lineWidth = isSel ? 2 : 1.5;
      ctx.fillRect(-r / Math.SQRT2, -r / Math.SQRT2, (r * 2) / Math.SQRT2, (r * 2) / Math.SQRT2);
      ctx.strokeRect(-r / Math.SQRT2, -r / Math.SQRT2, (r * 2) / Math.SQRT2, (r * 2) / Math.SQRT2);
      ctx.restore();
    });
  }

  // =========================================================================
  // SERVER COMMIT (1 ATOMIC OCC PATCH)
  // =========================================================================

  async function commitKeyframes(
    channelOverride?: KfChannelId,
    kfsOverride?: ScalarKeyframe[],
    staticOverride?: number,
    hint?: string,
  ) {
    if (!activeClip) return;
    const ch = channelOverride ?? activeChannel;
    const list = (kfsOverride ?? keyframes).slice().sort((a, b) => a.tick - b.tick);
    try {
      await cb.fetchJson("/api/clip/keyframes", {
        method: "POST",
        body: JSON.stringify({
          clip_id: activeClip.id,
          channel: ch,
          keyframes: list,
          static_value: staticOverride ?? (list.length === 0 ? staticVal : undefined),
        }),
      });
      await cb.refreshState();
      if (ch === "gain_db") {
        await cb.refreshAudioMix();
      }
      const msg = hint ?? `Keyframes gespeichert (${activeClip.id}.${ch}: ${list.length} Punkte)`;
      kfStatusEl.textContent = msg;
      cb.setStatusHint(msg);
    } catch (err) {
      kfStatusEl.textContent = `Fehler beim Speichern: ${String(err)}`;
    }
  }

  // =========================================================================
  // INTERACTIVE CANVAS EVENTS (DRAG KEYFRAMES, BEZIER HANDLES, PLAYHEAD)
  // =========================================================================

  function getCanvasPos(e: PointerEvent | MouseEvent) {
    const rect = canvas.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  }

  canvas.addEventListener("pointerdown", (e) => {
    if (!activeClip) return;
    const { x, y } = getCanvasPos(e);

    // 1. Check active Bezier tangent handles first
    if (selectedIdx >= 0 && selectedIdx < keyframes.length - 1) {
      const hp = bezierHandlePositions(selectedIdx);
      if (hp) {
        if (Math.hypot(x - hp.h1x, y - hp.h1y) <= 10) {
          dragMode = { kind: "handle1", segIdx: selectedIdx };
          canvas.setPointerCapture(e.pointerId);
          return;
        }
        if (Math.hypot(x - hp.h2x, y - hp.h2y) <= 10) {
          dragMode = { kind: "handle2", segIdx: selectedIdx };
          canvas.setPointerCapture(e.pointerId);
          return;
        }
      }
    }

    // 2. Check Keyframe diamonds
    for (let i = 0; i < keyframes.length; i++) {
      const kx = tickToX(keyframes[i].tick);
      const ky = valToY(keyframes[i].value);
      if (Math.hypot(x - kx, y - ky) <= 10) {
        selectedIdx = i;
        dragMode = { kind: "kf", idx: i };
        canvas.setPointerCapture(e.pointerId);
        syncSelectedControls();
        renderPointsList();
        drawGraph();
        return;
      }
    }

    // 3. Top header / empty click -> scrub playhead
    if (x >= PAD.left && x <= canvas.clientWidth - PAD.right) {
      dragMode = { kind: "playhead" };
      canvas.setPointerCapture(e.pointerId);
      const lt = xToTick(x);
      cb.seekPlayhead(activeClip.timeline_start + lt);
    }
  });

  canvas.addEventListener("pointermove", (e) => {
    if (!dragMode || !activeClip) return;
    const { x, y } = getCanvasPos(e);

    if (dragMode.kind === "playhead") {
      const lt = xToTick(x);
      cb.seekPlayhead(activeClip.timeline_start + lt);
      return;
    }

    if (dragMode.kind === "kf") {
      const kf = keyframes[dragMode.idx];
      if (!kf) return;
      kf.tick = xToTick(x);
      kf.value = yToVal(y);
      // Keep sorted while tracking moved keyframe object
      keyframes.sort((a, b) => a.tick - b.tick);
      selectedIdx = keyframes.indexOf(kf);
      dragMode = { kind: "kf", idx: selectedIdx };
      syncSelectedControls();
      drawGraph();
      return;
    }

    if (dragMode.kind === "handle1" || dragMode.kind === "handle2") {
      const a = keyframes[dragMode.segIdx];
      const b = keyframes[dragMode.segIdx + 1];
      if (!a || !b || a.interpolation.mode !== "cubic_bezier") return;
      const ax = tickToX(a.tick);
      const ay = valToY(a.value);
      const bx = tickToX(b.tick);
      const by = valToY(b.value);
      const dx = Math.max(8, bx - ax);
      const dy = Math.abs(by - ay) < 4 ? (by >= ay ? 4 : -4) : by - ay;
      const nx = Math.max(0.0, Math.min(1.0, (x - ax) / dx));
      const ny = Math.max(-0.8, Math.min(1.8, (y - ay) / dy));
      if (dragMode.kind === "handle1") {
        a.interpolation.x1 = nx;
        a.interpolation.y1 = ny;
      } else {
        a.interpolation.x2 = nx;
        a.interpolation.y2 = ny;
      }
      syncSelectedControls();
      drawGraph();
    }
  });

  canvas.addEventListener("pointerup", (e) => {
    if (!dragMode) return;
    const finished = dragMode;
    dragMode = null;
    try {
      canvas.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    if (finished.kind !== "playhead") {
      renderPointsList();
      void commitKeyframes();
    }
  });

  // Double-click inside plot -> add keyframe at cursor!
  canvas.addEventListener("dblclick", (e) => {
    if (!activeClip) return;
    const { x, y } = getCanvasPos(e);
    if (x < PAD.left || x > canvas.clientWidth - PAD.right) return;
    const tick = xToTick(x);
    const value = yToVal(y);
    const newKf: ScalarKeyframe = {
      tick,
      value,
      interpolation: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 },
    };
    keyframes.push(newKf);
    keyframes.sort((a, b) => a.tick - b.tick);
    selectedIdx = keyframes.indexOf(newKf);
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  // =========================================================================
  // TOOLBAR, PARAMETER INPUTS, EASING & MOTION PRESETS
  // =========================================================================

  btnAdd.addEventListener("click", () => {
    if (!activeClip) return;
    const lt = clipLocalTick(globalPlayheadTick);
    const val = evaluateScalarKeyframes(keyframes, staticVal, lt);
    const existingIdx = keyframes.findIndex((k) => Math.abs(k.tick - lt) < 35 * TICKS_PER_MS);
    if (existingIdx >= 0) {
      selectedIdx = existingIdx;
      keyframes[existingIdx].value = val;
    } else {
      const kf: ScalarKeyframe = {
        tick: lt,
        value: val,
        interpolation: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 },
      };
      keyframes.push(kf);
      keyframes.sort((a, b) => a.tick - b.tick);
      selectedIdx = keyframes.indexOf(kf);
    }
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  btnDel.addEventListener("click", () => {
    if (!activeClip || selectedIdx < 0 || selectedIdx >= keyframes.length) return;
    keyframes.splice(selectedIdx, 1);
    selectedIdx = Math.min(selectedIdx, keyframes.length - 1);
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  btnPrev.addEventListener("click", () => {
    if (!activeClip || keyframes.length === 0) return;
    const lt = clipLocalTick(globalPlayheadTick);
    const prev = [...keyframes].reverse().find((k) => k.tick < lt - 5 * TICKS_PER_MS);
    const target = prev ?? keyframes[0];
    selectedIdx = keyframes.indexOf(target);
    cb.seekPlayhead(activeClip.timeline_start + target.tick);
    syncSelectedControls();
    renderPointsList();
    drawGraph();
  });

  btnNext.addEventListener("click", () => {
    if (!activeClip || keyframes.length === 0) return;
    const lt = clipLocalTick(globalPlayheadTick);
    const next = keyframes.find((k) => k.tick > lt + 5 * TICKS_PER_MS);
    const target = next ?? keyframes[keyframes.length - 1];
    selectedIdx = keyframes.indexOf(target);
    cb.seekPlayhead(activeClip.timeline_start + target.tick);
    syncSelectedControls();
    renderPointsList();
    drawGraph();
  });

  btnClear.addEventListener("click", () => {
    if (!activeClip) return;
    const meta = getChannelMeta(activeChannel);
    keyframes = [];
    selectedIdx = -1;
    staticVal = meta.defaultVal;
    autoFitY();
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes(activeChannel, [], meta.defaultVal, `Kanal ${meta.label} auf Statisch (${meta.defaultVal}) zurückgesetzt`);
  });

  btnFit.addEventListener("click", () => {
    autoFitY();
    drawGraph();
  });

  selInterp.addEventListener("change", () => {
    if (selectedIdx < 0 || selectedIdx >= keyframes.length) return;
    const mode = selInterp.value;
    if (mode === "hold") keyframes[selectedIdx].interpolation = { mode: "hold" };
    else if (mode === "linear") keyframes[selectedIdx].interpolation = { mode: "linear" };
    else if (mode === "cubic_bezier") {
      keyframes[selectedIdx].interpolation = { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 };
    } else if (mode === "spring") {
      keyframes[selectedIdx].interpolation = { mode: "spring", mass: 1.0, stiffness: 180, damping: 14 };
    }
    autoFitY();
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  inKfTime.addEventListener("change", () => {
    if (!activeClip || selectedIdx < 0 || selectedIdx >= keyframes.length) return;
    const sec = Math.max(0, Math.min(activeClip.duration / TICKS_PER_SEC, Number(inKfTime.value) || 0));
    const kf = keyframes[selectedIdx];
    kf.tick = Math.round(sec * TICKS_PER_SEC);
    keyframes.sort((a, b) => a.tick - b.tick);
    selectedIdx = keyframes.indexOf(kf);
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  inKfVal.addEventListener("change", () => {
    if (!activeClip || selectedIdx < 0 || selectedIdx >= keyframes.length) return;
    const meta = getChannelMeta(activeChannel);
    const v = (Number(inKfVal.value) || 0) / meta.displayScale;
    keyframes[selectedIdx].value = Math.max(meta.minVal, Math.min(meta.maxVal, v));
    autoFitY();
    syncSelectedControls();
    renderPointsList();
    drawGraph();
    void commitKeyframes();
  });

  const onSpringInput = (commit: boolean) => {
    if (selectedIdx < 0 || selectedIdx >= keyframes.length) return;
    const kf = keyframes[selectedIdx];
    if (kf.interpolation.mode !== "spring") return;
    kf.interpolation.mass = Number(slMass.value);
    kf.interpolation.stiffness = Number(slStiff.value);
    kf.interpolation.damping = Number(slDamp.value);
    valMass.textContent = kf.interpolation.mass.toFixed(2);
    valStiff.textContent = String(Math.round(kf.interpolation.stiffness));
    valDamp.textContent = kf.interpolation.damping.toFixed(1);
    autoFitY();
    drawGraph();
    if (commit) void commitKeyframes();
  };
  for (const sl of [slMass, slStiff, slDamp]) {
    sl.addEventListener("input", () => onSpringInput(false));
    sl.addEventListener("change", () => onSpringInput(true));
  }

  // Render 1-Click Easing Presets
  easingBar.innerHTML = "";
  for (const preset of EASING_PRESETS) {
    const b = document.createElement("button");
    b.className = "kf-preset-btn";
    b.textContent = preset.label;
    b.addEventListener("click", () => {
      if (!activeClip || keyframes.length === 0) return;
      const idx = selectedIdx >= 0 ? selectedIdx : 0;
      keyframes[idx].interpolation = { ...preset.interp } as KfInterpolation;
      selectedIdx = idx;
      autoFitY();
      syncSelectedControls();
      renderPointsList();
      drawGraph();
      void commitKeyframes(undefined, undefined, undefined, `Easing „${preset.label}“ angewendet`);
    });
    easingBar.appendChild(b);
  }

  // 1-Click Motion Presets (applies complete ready-to-use animations)
  motionBar.querySelectorAll<HTMLButtonElement>("[data-motion]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (!activeClip) return;
      const dur = Math.max(TICKS_PER_SEC, activeClip.duration);
      const kind = btn.dataset.motion;
      if (kind === "ken_burns" && !activeIsAudio) {
        const kfs: ScalarKeyframe[] = [
          { tick: 0, value: 1.0, interpolation: { mode: "cubic_bezier", x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 } },
          { tick: dur, value: 1.15, interpolation: { mode: "linear" } },
        ];
        await commitKeyframes("scale_x", kfs, undefined, "Ken Burns Zoom (1.00× → 1.15×) angewendet");
        await commitKeyframes("scale_y", kfs, undefined, "Ken Burns Zoom (1.00× → 1.15×) angewendet");
        activeChannel = "scale_x";
      } else if (kind === "fade_inout" && !activeIsAudio) {
        const fade = Math.min(Math.round(dur * 0.2), TICKS_PER_SEC);
        const kfs: ScalarKeyframe[] = [
          { tick: 0, value: 0.0, interpolation: { mode: "cubic_bezier", x1: 0.16, y1: 1.0, x2: 0.3, y2: 1.0 } },
          { tick: fade, value: 1.0, interpolation: { mode: "linear" } },
          { tick: Math.max(fade + 100, dur - fade), value: 1.0, interpolation: { mode: "cubic_bezier", x1: 0.7, y1: 0.0, x2: 0.84, y2: 0.0 } },
          { tick: dur, value: 0.0, interpolation: { mode: "linear" } },
        ];
        activeChannel = "opacity";
        await commitKeyframes("opacity", kfs, undefined, "Fade In / Out (Opacity) angewendet");
      } else if (kind === "spring_pop" && !activeIsAudio) {
        const settle = Math.min(Math.round(dur * 0.5), Math.round(1.2 * TICKS_PER_SEC));
        const kfs: ScalarKeyframe[] = [
          { tick: 0, value: 0.25, interpolation: { mode: "spring", mass: 1.0, stiffness: 200, damping: 11 } },
          { tick: settle, value: 1.0, interpolation: { mode: "linear" } },
        ];
        await commitKeyframes("scale_x", kfs, undefined, "Spring Pop-In angewendet");
        await commitKeyframes("scale_y", kfs, undefined, "Spring Pop-In angewendet");
        activeChannel = "scale_x";
      } else if (kind === "slide_left" && !activeIsAudio) {
        const slideDur = Math.min(Math.round(dur * 0.35), Math.round(0.9 * TICKS_PER_SEC));
        const kfs: ScalarKeyframe[] = [
          { tick: 0, value: -640, interpolation: { mode: "cubic_bezier", x1: 0.16, y1: 1.0, x2: 0.3, y2: 1.0 } },
          { tick: slideDur, value: 0, interpolation: { mode: "linear" } },
        ];
        activeChannel = "pos_x";
        await commitKeyframes("pos_x", kfs, undefined, "Slide-In von links angewendet");
      } else if (kind === "audio_dip") {
        const p1 = Math.round(dur * 0.2);
        const p2 = Math.round(dur * 0.3);
        const p3 = Math.round(dur * 0.7);
        const p4 = Math.round(dur * 0.8);
        const kfs: ScalarKeyframe[] = [
          { tick: 0, value: 0, interpolation: { mode: "linear" } },
          { tick: p1, value: 0, interpolation: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 } },
          { tick: p2, value: -14, interpolation: { mode: "linear" } },
          { tick: p3, value: -14, interpolation: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 } },
          { tick: p4, value: 0, interpolation: { mode: "linear" } },
        ];
        activeChannel = "gain_db";
        await commitKeyframes("gain_db", kfs, undefined, "Audio-Ducking-Dip (-14 dB) angewendet");
      }
    });
  });

  // Quick Keyframe diamond buttons in Video Inspector (`data-kf-toggle="pos_x"` etc.)
  document.querySelectorAll<HTMLButtonElement>("[data-kf-toggle]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const ch = btn.dataset.kfToggle as KfChannelId | undefined;
      if (ch) void toggleKeyframeAtPlayhead(ch);
    });
  });

  function updateInspectorDiamonds() {
    document.querySelectorAll<HTMLButtonElement>("[data-kf-toggle]").forEach((btn) => {
      const ch = btn.dataset.kfToggle as KfChannelId | undefined;
      if (!ch || !activeClip) {
        btn.classList.remove("active");
        btn.disabled = true;
        return;
      }
      btn.disabled = activeIsAudio && ch !== "gain_db";
      const d = extractChannelData(activeClip, ch);
      btn.classList.toggle("active", d.keyframed);
    });
  }

  async function toggleKeyframeAtPlayhead(channel: KfChannelId) {
    if (!activeClip) return;
    activeChannel = channel;
    const data = extractChannelData(activeClip, channel);
    const lt = clipLocalTick(globalPlayheadTick);
    const list = data.keyframes.slice();
    const curVal = evaluateScalarKeyframes(list, data.staticValue, lt);
    const nearIdx = list.findIndex((k) => Math.abs(k.tick - lt) < 35 * TICKS_PER_MS);
    if (nearIdx >= 0) {
      list.splice(nearIdx, 1);
    } else {
      list.push({
        tick: lt,
        value: curVal,
        interpolation: { mode: "cubic_bezier", x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 },
      });
      list.sort((a, b) => a.tick - b.tick);
    }
    await commitKeyframes(channel, list, data.staticValue, `Keyframe ${nearIdx >= 0 ? "entfernt" : "gesetzt"} (${channel} @ ${(lt / TICKS_PER_SEC).toFixed(2)}s)`);
    cb.openKeyframesTab();
  }

  // Redraw cleanly on resize
  const ro = new ResizeObserver(() => {
    if (activeClip) drawGraph();
  });
  ro.observe(canvas);

  return {
    syncClip(clip: KfClipLike | null, isAudioTrack: boolean) {
      activeClip = clip;
      activeIsAudio = isAudioTrack;
      if (!clip) {
        emptyHint.classList.remove("hidden");
        bodyEl.classList.add("hidden");
        clipBadge.textContent = "--";
        updateInspectorDiamonds();
        return;
      }
      emptyHint.classList.add("hidden");
      bodyEl.classList.remove("hidden");
      clipBadge.textContent = `${clip.id} (${(clip.duration / TICKS_PER_SEC).toFixed(2)}s)`;
      if (isAudioTrack && activeChannel !== "gain_db") {
        activeChannel = "gain_db";
      }
      loadChannelFromClip();
      updateInspectorDiamonds();
    },
    updatePlayhead(globalTick: number) {
      globalPlayheadTick = globalTick;
      if (activeClip && !bodyEl.classList.contains("hidden")) {
        drawGraph();
      }
    },
    focusChannel(channel: KfChannelId) {
      activeChannel = channel;
      if (activeClip) loadChannelFromClip();
    },
    toggleKeyframeAtPlayhead,
  };
}
