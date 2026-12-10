/**
 * AetherCut Studio — Manuelle Panel-Splitter, Spur-Höhen-Verstellung &
 * Interaktive Volumenkurven direkt in Audio-Spuren auf der Timeline.
 */

import {
  TICKS_PER_MS,
  TICKS_PER_SEC,
  evaluateScalarKeyframes,
  extractChannelData,
  type KfClipLike,
  type ScalarKeyframe,
} from "./keyframes";

// =========================================================================
// 1. PERSISTENTE PANEL-SPLITTER & SPUR-HÖHEN-VERWALTUNG
// =========================================================================

const STORAGE_KEY = "aethercut.studio.layout.v1";

interface SavedLayout {
  leftW: number;
  rightW: number;
  timelineH: number;
  trackHdrW: number;
  defaultVideoH: number;
  defaultAudioH: number;
  perTrackH: Record<string, number>;
}

const DEFAULT_LAYOUT: SavedLayout = {
  leftW: 245,
  rightW: 395,
  timelineH: 310,
  trackHdrW: 215,
  defaultVideoH: 66,
  defaultAudioH: 76,
  perTrackH: {},
};

export interface LayoutManager {
  getTrackHeight: (trackId: string, isAudio: boolean) => number;
  attachTrackResizeHandle: (
    hdrEl: HTMLElement,
    laneEl: HTMLElement,
    trackId: string,
    isAudio: boolean,
  ) => void;
  applyAll: () => void;
}

export function initLayoutResizers(onTrackHeightsChanged: () => void): LayoutManager {
  let layout: SavedLayout = { ...DEFAULT_LAYOUT, perTrackH: {} };
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<SavedLayout>;
      layout = {
        ...DEFAULT_LAYOUT,
        ...parsed,
        perTrackH: { ...(parsed.perTrackH ?? {}) },
      };
    }
  } catch {
    // ignore storage errors
  }

  function save() {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(layout));
    } catch {
      // ignore
    }
  }

  const root = document.documentElement;
  const thSlider = document.getElementById("tl-track-height") as HTMLInputElement | null;
  const btnThMinus = document.getElementById("btn-th-minus") as HTMLButtonElement | null;
  const btnThPlus = document.getElementById("btn-th-plus") as HTMLButtonElement | null;

  function applyAll() {
    const maxTl = Math.max(220, Math.round(window.innerHeight * 0.74));
    layout.leftW = Math.max(150, Math.min(540, layout.leftW));
    layout.rightW = Math.max(290, Math.min(820, layout.rightW));
    layout.timelineH = Math.max(150, Math.min(maxTl, layout.timelineH));
    layout.trackHdrW = Math.max(150, Math.min(360, layout.trackHdrW));

    root.style.setProperty("--left-dock-w", `${Math.round(layout.leftW)}px`);
    root.style.setProperty("--right-dock-w", `${Math.round(layout.rightW)}px`);
    root.style.setProperty("--timeline-h", `${Math.round(layout.timelineH)}px`);
    root.style.setProperty("--track-hdr-w", `${Math.round(layout.trackHdrW)}px`);
    if (thSlider) {
      thSlider.value = String(Math.round(layout.defaultVideoH));
    }
  }

  // Helper to attach pointer drag to a panel splitter bar
  function bindSplitter(
    id: string,
    axis: "x" | "y",
    getInitial: () => number,
    onDrag: (initial: number, delta: number) => void,
    onReset: () => void,
  ) {
    const el = document.getElementById(id);
    if (!el) return;
    let startPos = 0;
    let initVal = 0;
    let active = false;

    el.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      active = true;
      startPos = axis === "x" ? e.clientX : e.clientY;
      initVal = getInitial();
      el.classList.add("dragging");
      document.body.classList.add(axis === "x" ? "resizing-col" : "resizing-row");
      el.setPointerCapture(e.pointerId);
    });

    el.addEventListener("pointermove", (e) => {
      if (!active) return;
      const cur = axis === "x" ? e.clientX : e.clientY;
      onDrag(initVal, cur - startPos);
      applyAll();
    });

    const finish = (e: PointerEvent) => {
      if (!active) return;
      active = false;
      el.classList.remove("dragging");
      document.body.classList.remove("resizing-col", "resizing-row");
      try {
        el.releasePointerCapture(e.pointerId);
      } catch {
        // ignore
      }
      save();
    };
    el.addEventListener("pointerup", finish);
    el.addEventListener("pointercancel", finish);

    el.addEventListener("dblclick", () => {
      onReset();
      applyAll();
      save();
    });
  }

  bindSplitter(
    "split-left",
    "x",
    () => layout.leftW,
    (init, d) => {
      layout.leftW = init + d;
    },
    () => {
      layout.leftW = DEFAULT_LAYOUT.leftW;
    },
  );

  bindSplitter(
    "split-right",
    "x",
    () => layout.rightW,
    (init, d) => {
      layout.rightW = init - d;
    },
    () => {
      layout.rightW = DEFAULT_LAYOUT.rightW;
    },
  );

  bindSplitter(
    "split-timeline",
    "y",
    () => layout.timelineH,
    (init, d) => {
      layout.timelineH = init - d;
    },
    () => {
      layout.timelineH = DEFAULT_LAYOUT.timelineH;
    },
  );

  bindSplitter(
    "split-track-hdr",
    "x",
    () => layout.trackHdrW,
    (init, d) => {
      layout.trackHdrW = init + d;
    },
    () => {
      layout.trackHdrW = DEFAULT_LAYOUT.trackHdrW;
    },
  );

  // Global Track Height Slider & -/+ Buttons (resizes all tracks cleanly)
  function setGlobalTrackHeight(h: number) {
    const clamped = Math.max(40, Math.min(200, Math.round(h)));
    layout.defaultVideoH = clamped;
    layout.defaultAudioH = Math.max(54, Math.min(220, clamped + 10));
    layout.perTrackH = {}; // reset per-track overrides so global slider affects all tracks predictably
    if (thSlider) thSlider.value = String(clamped);
    save();
    onTrackHeightsChanged();
  }

  if (thSlider) {
    thSlider.addEventListener("input", () => setGlobalTrackHeight(Number(thSlider.value)));
  }
  if (btnThMinus) {
    btnThMinus.addEventListener("click", () => setGlobalTrackHeight(layout.defaultVideoH - 14));
  }
  if (btnThPlus) {
    btnThPlus.addEventListener("click", () => setGlobalTrackHeight(layout.defaultVideoH + 14));
  }

  window.addEventListener("resize", applyAll);
  applyAll();

  return {
    getTrackHeight(trackId: string, isAudio: boolean): number {
      const custom = layout.perTrackH[trackId];
      if (typeof custom === "number" && Number.isFinite(custom)) {
        return Math.max(38, Math.min(240, custom));
      }
      return isAudio ? layout.defaultAudioH : layout.defaultVideoH;
    },
    attachTrackResizeHandle(hdrEl, laneEl, trackId, isAudio) {
      const attach = (parent: HTMLElement) => {
        const handle = document.createElement("div");
        handle.className = "track-resize-handle";
        handle.title = "Spur-Höhe ziehen · Doppelklick = Standard";
        let startY = 0;
        let initH = 66;
        let active = false;

        handle.addEventListener("pointerdown", (e) => {
          e.stopPropagation();
          e.preventDefault();
          active = true;
          startY = e.clientY;
          initH = hdrEl.getBoundingClientRect().height || (isAudio ? layout.defaultAudioH : layout.defaultVideoH);
          handle.classList.add("dragging");
          document.body.classList.add("resizing-row");
          handle.setPointerCapture(e.pointerId);
        });
        handle.addEventListener("pointermove", (e) => {
          if (!active) return;
          const nextH = Math.max(38, Math.min(240, Math.round(initH + (e.clientY - startY))));
          layout.perTrackH[trackId] = nextH;
          hdrEl.style.height = `${nextH}px`;
          laneEl.style.height = `${nextH}px`;
        });
        const end = (e: PointerEvent) => {
          if (!active) return;
          active = false;
          handle.classList.remove("dragging");
          document.body.classList.remove("resizing-row");
          try {
            handle.releasePointerCapture(e.pointerId);
          } catch {
            // ignore
          }
          save();
        };
        handle.addEventListener("pointerup", end);
        handle.addEventListener("pointercancel", end);
        handle.addEventListener("dblclick", (e) => {
          e.stopPropagation();
          delete layout.perTrackH[trackId];
          const def = isAudio ? layout.defaultAudioH : layout.defaultVideoH;
          hdrEl.style.height = `${def}px`;
          laneEl.style.height = `${def}px`;
          save();
        });
        parent.appendChild(handle);
      };
      attach(hdrEl);
      attach(laneEl);
    },
    applyAll,
  };
}

// =========================================================================
// 2. INTERAKTIVE VOLUMENKURVE & FADE-HANDLES DIREKT IN TIMELINE-AUDIOSPUREN
// =========================================================================

export interface InlineVolumeClip extends KfClipLike {
  audio?: {
    gain_db: unknown;
    fade_in_ticks: number;
    fade_out_ticks: number;
    muted: boolean;
  } | null;
}

export interface InlineVolumeCallbacks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  showHud: (x: number, y: number, text: string) => void;
  hideHud: () => void;
  setStatusHint: (msg: string) => void;
  onSelectClip: () => void;
}

/**
 * Renders and wires an interactive Volume Rubberband Curve (clip.audio.gain_db)
 * plus draggable Equal-Power Fade-In / Fade-Out corner handles directly inside a timeline audio clip!
 *
 * Interactions:
 *   - Drag rubberband line (static): adjusts overall Clip Gain (-36..+12 dB)
 *   - Double-click or Alt+Click on line: inserts a Volume Keyframe point
 *   - Drag Volume Keyframe dot: moves time & dB live directly in the track
 *   - Right-click Volume Keyframe dot: deletes that point
 *   - Drag top-left / top-right amber Fade triangles: adjusts audio Fade-In / Fade-Out (ms)
 */
export function attachClipVolumeCurveOverlay(
  bar: HTMLElement,
  clip: InlineVolumeClip,
  cb: InlineVolumeCallbacks,
) {
  const overlay = document.createElement("div");
  overlay.className = "clip-vol-overlay";

  const svgNS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(svgNS, "svg");
  svg.setAttribute("class", "clip-vol-svg");
  svg.setAttribute("viewBox", "0 0 1000 100");
  svg.setAttribute("preserveAspectRatio", "none");

  const refZero = document.createElementNS(svgNS, "line");
  refZero.setAttribute("class", "clip-vol-zero");
  refZero.setAttribute("x1", "0");
  refZero.setAttribute("x2", "1000");

  const fadeInPoly = document.createElementNS(svgNS, "polygon");
  fadeInPoly.setAttribute("class", "clip-vol-fade-shade");
  const fadeOutPoly = document.createElementNS(svgNS, "polygon");
  fadeOutPoly.setAttribute("class", "clip-vol-fade-shade");

  const curvePath = document.createElementNS(svgNS, "polyline");
  curvePath.setAttribute("class", "clip-vol-line");

  const hitPath = document.createElementNS(svgNS, "polyline");
  hitPath.setAttribute("class", "clip-vol-hit");

  svg.append(refZero, fadeInPoly, fadeOutPoly, curvePath, hitPath);
  overlay.appendChild(svg);

  const dotsLayer = document.createElement("div");
  dotsLayer.className = "clip-vol-dots";
  overlay.appendChild(dotsLayer);

  const fadeInHandle = document.createElement("div");
  fadeInHandle.className = "clip-fade-handle in";
  fadeInHandle.title = "Audio Fade-In ziehen";
  const fadeOutHandle = document.createElement("div");
  fadeOutHandle.className = "clip-fade-handle out";
  fadeOutHandle.title = "Audio Fade-Out ziehen";
  overlay.append(fadeInHandle, fadeOutHandle);

  const gData = extractChannelData(clip, "gain_db");
  const kfs: ScalarKeyframe[] = gData.keyframes.map((k) => ({ ...k, interpolation: { ...k.interpolation } }));
  let staticDb = gData.staticValue;
  let fadeInMs = Math.round((clip.audio?.fade_in_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS);
  let fadeOutMs = Math.round((clip.audio?.fade_out_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS);

  const durTicks = Math.max(1, clip.duration);
  const durMs = durTicks / TICKS_PER_MS;

  // Map +12 dB (top = 8%) .. -36 dB (bottom = 92%)
  const dbToPct = (db: number) => {
    const clamped = Math.max(-36, Math.min(12, db));
    const norm = (clamped + 36) / 48; // 0..1
    return 92 - norm * 84;
  };
  const pctToDb = (pct: number) => {
    const norm = Math.max(0, Math.min(1, (92 - pct) / 84));
    return Math.round((-36 + norm * 48) * 2) / 2;
  };

  refZero.setAttribute("y1", String(dbToPct(0)));
  refZero.setAttribute("y2", String(dbToPct(0)));

  async function commitKeyframes(msg: string) {
    const sorted = kfs.slice().sort((a, b) => a.tick - b.tick);
    try {
      await cb.fetchJson("/api/clip/keyframes", {
        method: "POST",
        body: JSON.stringify({
          clip_id: clip.id,
          channel: "gain_db",
          keyframes: sorted,
          static_value: sorted.length === 0 ? staticDb : undefined,
        }),
      });
      await cb.refreshState();
      await cb.refreshAudioMix();
      cb.setStatusHint(msg);
    } catch (err) {
      cb.setStatusHint(`Volumen-Fehler: ${String(err)}`);
    }
  }

  async function commitFades(msg: string) {
    try {
      await cb.fetchJson("/api/clip/audio", {
        method: "POST",
        body: JSON.stringify({
          clip_id: clip.id,
          fade_in_ms: Math.max(0, Math.round(fadeInMs)),
          fade_out_ms: Math.max(0, Math.round(fadeOutMs)),
        }),
      });
      await cb.refreshState();
      await cb.refreshAudioMix();
      cb.setStatusHint(msg);
    } catch (err) {
      cb.setStatusHint(`Fade-Fehler: ${String(err)}`);
    }
  }

  function renderOverlay() {
    // 1. Curve points (60 samples for smooth bezier/spring)
    const pts: string[] = [];
    for (let i = 0; i <= 60; i++) {
      const f = i / 60;
      const g = evaluateScalarKeyframes(kfs, staticDb, f * durTicks);
      pts.push(`${(f * 1000).toFixed(1)},${dbToPct(g).toFixed(1)}`);
    }
    const ptsStr = pts.join(" ");
    curvePath.setAttribute("points", ptsStr);
    hitPath.setAttribute("points", ptsStr);

    // 2. Fade-In / Fade-Out shading & handles
    const fiPct = Math.min(48, Math.max(0, (fadeInMs / Math.max(1, durMs)) * 100));
    const foPct = Math.min(48, Math.max(0, (fadeOutMs / Math.max(1, durMs)) * 100));
    fadeInHandle.style.left = `${fiPct}%`;
    fadeOutHandle.style.right = `${foPct}%`;
    fadeInPoly.setAttribute("points", fiPct > 0.3 ? `0,0 ${(fiPct * 10).toFixed(1)},0 0,100` : "");
    fadeOutPoly.setAttribute(
      "points",
      foPct > 0.3 ? `1000,0 ${((100 - foPct) * 10).toFixed(1)},0 1000,100` : "",
    );

    // 3. Draggable keyframe nodes
    dotsLayer.innerHTML = "";
    kfs.forEach((kf, idx) => {
      const dot = document.createElement("div");
      dot.className = "clip-vol-dot";
      dot.style.left = `${(kf.tick / durTicks) * 100}%`;
      dot.style.top = `${dbToPct(kf.value)}%`;
      dot.title = `Volume-Punkt @ +${(kf.tick / TICKS_PER_SEC).toFixed(2)}s: ${kf.value >= 0 ? "+" : ""}${kf.value.toFixed(1)} dB (Ziehen · Rechtsklick = Löschen)`;

      dot.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        e.preventDefault();
        cb.onSelectClip();
        dot.setPointerCapture(e.pointerId);
        let moved = false;

        const onMove = (ev: PointerEvent) => {
          moved = true;
          const r = overlay.getBoundingClientRect();
          const fx = Math.max(0, Math.min(1, (ev.clientX - r.left) / Math.max(1, r.width)));
          const fyPct = Math.max(0, Math.min(100, ((ev.clientY - r.top) / Math.max(1, r.height)) * 100));
          kf.tick = Math.round(fx * durTicks);
          kf.value = pctToDb(fyPct);
          kfs.sort((a, b) => a.tick - b.tick);
          cb.showHud(
            ev.clientX,
            ev.clientY,
            `Volumen @ +${(kf.tick / TICKS_PER_SEC).toFixed(2)}s: ${kf.value >= 0 ? "+" : ""}${kf.value.toFixed(1)} dB`,
          );
          // Update SVG + dot position live without destroying captured element
          const p2: string[] = [];
          for (let i = 0; i <= 60; i++) {
            const f = i / 60;
            const g = evaluateScalarKeyframes(kfs, staticDb, f * durTicks);
            p2.push(`${(f * 1000).toFixed(1)},${dbToPct(g).toFixed(1)}`);
          }
          const s2 = p2.join(" ");
          curvePath.setAttribute("points", s2);
          hitPath.setAttribute("points", s2);
          dot.style.left = `${(kf.tick / durTicks) * 100}%`;
          dot.style.top = `${dbToPct(kf.value)}%`;
        };

        const onUp = (ev: PointerEvent) => {
          dot.removeEventListener("pointermove", onMove);
          dot.removeEventListener("pointerup", onUp);
          dot.removeEventListener("pointercancel", onUp);
          cb.hideHud();
          try {
            dot.releasePointerCapture(ev.pointerId);
          } catch {
            // ignore
          }
          if (moved) {
            renderOverlay();
            void commitKeyframes(
              `Volumenkurve aktualisiert (${clip.id}: ${kf.value >= 0 ? "+" : ""}${kf.value.toFixed(1)} dB)`,
            );
          }
        };

        dot.addEventListener("pointermove", onMove);
        dot.addEventListener("pointerup", onUp);
        dot.addEventListener("pointercancel", onUp);
      });

      dot.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        e.stopPropagation();
        kfs.splice(idx, 1);
        renderOverlay();
        void commitKeyframes(`Volumen-Punkt aus ${clip.id} entfernt`);
      });

      dotsLayer.appendChild(dot);
    });
  }

  // Drag rubberband line directly (static gain OR Alt+Click to add keyframe!)
  hitPath.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    cb.onSelectClip();

    const r = overlay.getBoundingClientRect();
    const fx = Math.max(0, Math.min(1, (e.clientX - r.left) / Math.max(1, r.width)));
    const fyPct = Math.max(0, Math.min(100, ((e.clientY - r.top) / Math.max(1, r.height)) * 100));

    if (e.altKey) {
      // Alt+Click adds keyframe right away
      const db = pctToDb(fyPct);
      kfs.push({ tick: Math.round(fx * durTicks), value: db, interpolation: { mode: "linear" } });
      kfs.sort((a, b) => a.tick - b.tick);
      renderOverlay();
      void commitKeyframes(`Volumen-Punkt gesetzt (${db >= 0 ? "+" : ""}${db.toFixed(1)} dB)`);
      return;
    }

    hitPath.setPointerCapture(e.pointerId);
    const startY = e.clientY;
    const origStatic = staticDb;
    const origKfs = kfs.map((k) => k.value);
    let moved = false;

    const onMove = (ev: PointerEvent) => {
      if (Math.abs(ev.clientY - startY) < 2) return;
      moved = true;
      const rect = overlay.getBoundingClientRect();
      const deltaPct = ((ev.clientY - startY) / Math.max(1, rect.height)) * 100;
      const deltaDb = Math.round((-(deltaPct / 84) * 48) * 2) / 2;
      if (kfs.length === 0) {
        staticDb = Math.max(-36, Math.min(12, origStatic + deltaDb));
        cb.showHud(ev.clientX, ev.clientY, `Clip-Volumen: ${staticDb >= 0 ? "+" : ""}${staticDb.toFixed(1)} dB`);
      } else {
        kfs.forEach((k, i) => {
          k.value = Math.max(-36, Math.min(12, origKfs[i] + deltaDb));
        });
        cb.showHud(ev.clientX, ev.clientY, `Volumenkurve verschoben: ${deltaDb >= 0 ? "+" : ""}${deltaDb.toFixed(1)} dB`);
      }
      renderOverlay();
    };

    const onUp = (ev: PointerEvent) => {
      hitPath.removeEventListener("pointermove", onMove);
      hitPath.removeEventListener("pointerup", onUp);
      hitPath.removeEventListener("pointercancel", onUp);
      cb.hideHud();
      try {
        hitPath.releasePointerCapture(ev.pointerId);
      } catch {
        // ignore
      }
      if (moved && ev.type === "pointerup") {
        void commitKeyframes(
          kfs.length === 0
            ? `Clip-Volumen: ${staticDb >= 0 ? "+" : ""}${staticDb.toFixed(1)} dB`
            : `Volumenkurve in ${clip.id} aktualisiert`,
        );
      }
    };

    hitPath.addEventListener("pointermove", onMove);
    hitPath.addEventListener("pointerup", onUp);
    hitPath.addEventListener("pointercancel", onUp);
  });

  // Double-click on volume line -> insert Volume Keyframe point!
  hitPath.addEventListener("dblclick", (e) => {
    e.stopPropagation();
    e.preventDefault();
    const r = overlay.getBoundingClientRect();
    const fx = Math.max(0, Math.min(1, (e.clientX - r.left) / Math.max(1, r.width)));
    const fyPct = Math.max(0, Math.min(100, ((e.clientY - r.top) / Math.max(1, r.height)) * 100));
    const db = pctToDb(fyPct);
    const tick = Math.round(fx * durTicks);
    if (kfs.length === 0) {
      // Seed start + end anchors if this is the first point so the user immediately sees a bendable curve!
      kfs.push({ tick: 0, value: staticDb, interpolation: { mode: "linear" } });
      kfs.push({ tick, value: db, interpolation: { mode: "linear" } });
      kfs.push({ tick: durTicks, value: staticDb, interpolation: { mode: "linear" } });
    } else {
      kfs.push({ tick, value: db, interpolation: { mode: "linear" } });
    }
    kfs.sort((a, b) => a.tick - b.tick);
    renderOverlay();
    void commitKeyframes(`Volumen-Punkt gesetzt @ +${(tick / TICKS_PER_SEC).toFixed(2)}s (${db >= 0 ? "+" : ""}${db.toFixed(1)} dB)`);
  });

  // Draggable Fade-In & Fade-Out corner handles directly in Timeline
  const bindFadeHandle = (el: HTMLElement, isIn: boolean) => {
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      e.preventDefault();
      cb.onSelectClip();
      el.setPointerCapture(e.pointerId);
      let moved = false;

      const onMove = (ev: PointerEvent) => {
        moved = true;
        const r = overlay.getBoundingClientRect();
        const fx = Math.max(0, Math.min(1, (ev.clientX - r.left) / Math.max(1, r.width)));
        if (isIn) {
          fadeInMs = Math.round(Math.min(0.48, fx) * durMs);
          cb.showHud(ev.clientX, ev.clientY, `Audio Fade-In: ${fadeInMs} ms`);
        } else {
          fadeOutMs = Math.round(Math.min(0.48, 1 - fx) * durMs);
          cb.showHud(ev.clientX, ev.clientY, `Audio Fade-Out: ${fadeOutMs} ms`);
        }
        renderOverlay();
      };

      const onUp = (ev: PointerEvent) => {
        el.removeEventListener("pointermove", onMove);
        el.removeEventListener("pointerup", onUp);
        el.removeEventListener("pointercancel", onUp);
        cb.hideHud();
        try {
          el.releasePointerCapture(ev.pointerId);
        } catch {
          // ignore
        }
        if (moved && ev.type === "pointerup") {
          void commitFades(`Audio Fade ${isIn ? "In" : "Out"}: ${isIn ? fadeInMs : fadeOutMs} ms`);
        }
      };

      el.addEventListener("pointermove", onMove);
      el.addEventListener("pointerup", onUp);
      el.addEventListener("pointercancel", onUp);
    });
  };
  bindFadeHandle(fadeInHandle, true);
  bindFadeHandle(fadeOutHandle, false);

  renderOverlay();
  bar.appendChild(overlay);
}

// ============================================================================
// INTERACTIVE DRAGGABLE TRANSITION RAMPS DIRECTLY ON TIMELINE CLIPS
// ============================================================================

export interface InlineTransitionSpec {
  kind: { kind: string; rgba?: number[]; angle_deg?: number };
  duration_ticks: number;
}

export interface InlineTransitionClip {
  id: string;
  duration: number;
  transition_in?: InlineTransitionSpec | null;
  transition_out?: InlineTransitionSpec | null;
}

export interface InlineTransitionCallbacks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  refreshState: () => Promise<void>;
  showHud: (x: number, y: number, text: string) => void;
  hideHud: () => void;
  setStatusHint: (msg: string) => void;
  onSelectClip: () => void;
  isBladeMode: () => boolean;
}

const TRANSITION_CYCLE = [
  "cross_dissolve",
  "dip_to_color",
  "wipe",
  "slide",
  "zoom",
  "whip_pan",
  "luma_matte",
] as const;

function nextTransitionKind(current: string): string {
  const idx = TRANSITION_CYCLE.indexOf(current.toLowerCase() as (typeof TRANSITION_CYCLE)[number]);
  return TRANSITION_CYCLE[(idx + 1) % TRANSITION_CYCLE.length];
}

function transitionKindLabel(kind: string): string {
  switch (kind.toLowerCase()) {
    case "dip_to_color":
    case "dip_to_black":
      return "Dip to Black";
    case "wipe":
      return "Wipe";
    case "slide":
      return "Slide";
    case "zoom":
      return "Zoom Blur";
    case "whip_pan":
      return "Whip Pan";
    case "luma_matte":
      return "Luma Matte";
    default:
      return "Cross Dissolve";
  }
}

/**
 * Renders and wires interactive Transition-In / Transition-Out ramps & top-corner
 * drag handles directly on non-audio timeline clips (DaVinci Resolve style).
 *
 * Interactions:
 *   - Drag the yellow diagonal ramp OR top corner handle horizontally: resizes transition duration live (ms)
 *   - Drag from 0 ms inward: creates a CrossDissolve transition immediately
 *   - Drag back to < 40 ms (or right-click): removes the transition cleanly
 *   - Double-click ramp or handle: cycles through all 7 GPU transition kinds (or adds 500 ms if none)
 *   - Hold Shift while dragging: snaps to 100 ms steps
 */
export function attachClipTransitionRamps(
  bar: HTMLElement,
  clip: InlineTransitionClip,
  cb: InlineTransitionCallbacks,
) {
  const durTicks = Math.max(1, clip.duration);
  const durMs = durTicks / TICKS_PER_MS;

  let inMs =
    clip.transition_in && clip.transition_in.duration_ticks > 0
      ? Math.round(clip.transition_in.duration_ticks / TICKS_PER_MS)
      : 0;
  let outMs =
    clip.transition_out && clip.transition_out.duration_ticks > 0
      ? Math.round(clip.transition_out.duration_ticks / TICKS_PER_MS)
      : 0;
  let inKind = clip.transition_in?.kind?.kind || "cross_dissolve";
  let outKind = clip.transition_out?.kind?.kind || "cross_dissolve";

  const svgNS = "http://www.w3.org/2000/svg";

  const buildRampEl = (side: "in" | "out") => {
    const el = document.createElement("div");
    el.className = `clip-tr-indicator ${side}`;
    const svg = document.createElementNS(svgNS, "svg");
    svg.setAttribute("class", "clip-tr-svg");
    svg.setAttribute("viewBox", "0 0 100 100");
    svg.setAttribute("preserveAspectRatio", "none");
    const line = document.createElementNS(svgNS, "line");
    line.setAttribute("class", "clip-tr-line");
    if (side === "in") {
      line.setAttribute("x1", "100");
      line.setAttribute("y1", "0");
      line.setAttribute("x2", "0");
      line.setAttribute("y2", "100");
    } else {
      line.setAttribute("x1", "0");
      line.setAttribute("y1", "0");
      line.setAttribute("x2", "100");
      line.setAttribute("y2", "100");
    }
    svg.appendChild(line);
    el.appendChild(svg);
    return el;
  };

  const trInEl = buildRampEl("in");
  const trOutEl = buildRampEl("out");

  const trInHandle = document.createElement("div");
  trInHandle.className = "clip-tr-handle in";
  const trOutHandle = document.createElement("div");
  trOutHandle.className = "clip-tr-handle out";

  function renderRamps() {
    const inPct = inMs > 0 ? Math.min(85, Math.max(1.5, (inMs / Math.max(1, durMs)) * 100)) : 0;
    const outPct = outMs > 0 ? Math.min(85, Math.max(1.5, (outMs / Math.max(1, durMs)) * 100)) : 0;

    if (inMs > 0) {
      trInEl.style.display = "";
      trInEl.style.width = `${inPct}%`;
      const lbl = transitionKindLabel(inKind);
      trInEl.title = `Transition In: ${lbl} (${inMs} ms)\nZiehen = Dauer ändern · Doppelklick = Typ wechseln · Rechtsklick = Entfernen`;
      trInHandle.classList.add("active");
      trInHandle.style.left = `clamp(0px, calc(${inPct}% - 6px), calc(100% - 12px))`;
      trInHandle.title = trInEl.title;
    } else {
      trInEl.style.display = "none";
      trInEl.style.width = "0%";
      trInHandle.classList.remove("active");
      trInHandle.style.left = "0px";
      trInHandle.title = "Transition In aufziehen (Ziehen = Cross Dissolve · Doppelklick = 500 ms)";
    }

    if (outMs > 0) {
      trOutEl.style.display = "";
      trOutEl.style.width = `${outPct}%`;
      const lbl = transitionKindLabel(outKind);
      trOutEl.title = `Transition Out: ${lbl} (${outMs} ms)\nZiehen = Dauer ändern · Doppelklick = Typ wechseln · Rechtsklick = Entfernen`;
      trOutHandle.classList.add("active");
      trOutHandle.style.right = `clamp(0px, calc(${outPct}% - 6px), calc(100% - 12px))`;
      trOutHandle.title = trOutEl.title;
    } else {
      trOutEl.style.display = "none";
      trOutEl.style.width = "0%";
      trOutHandle.classList.remove("active");
      trOutHandle.style.right = "0px";
      trOutHandle.title = "Transition Out aufziehen (Ziehen = Cross Dissolve · Doppelklick = 500 ms)";
    }
  }

  async function commitTransition(isIn: boolean, ms: number, kind: string) {
    const cleanKind = ms > 0 ? (kind === "none" ? "cross_dissolve" : kind) : "none";
    const cleanMs = ms > 0 ? Math.max(50, Math.min(10_000, Math.round(ms))) : 0;
    const payload: Record<string, unknown> = { clip_id: clip.id };
    if (isIn) {
      payload.transition_in = { kind: cleanKind, duration_ms: cleanMs };
    } else {
      payload.transition_out = { kind: cleanKind, duration_ms: cleanMs };
    }
    try {
      await cb.fetchJson("/api/clip/properties", {
        method: "POST",
        body: JSON.stringify(payload),
      });
      await cb.refreshState();
      const side = isIn ? "In" : "Out";
      cb.setStatusHint(
        cleanMs > 0
          ? `Transition ${side} (${clip.id}): ${transitionKindLabel(cleanKind)} · ${cleanMs} ms`
          : `Transition ${side} aus ${clip.id} entfernt`,
      );
    } catch (err) {
      cb.setStatusHint(`Transition-Fehler: ${String(err)}`);
    }
  }

  const bindInteractive = (el: HTMLElement, isIn: boolean) => {
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || cb.isBladeMode()) return;
      e.stopPropagation();
      e.preventDefault();
      cb.onSelectClip();
      try {
        el.setPointerCapture(e.pointerId);
      } catch {
        // ignore synthetic events
      }

      const startX = e.clientX;
      const startMs = isIn ? inMs : outMs;
      const activeRamp = isIn ? trInEl : trOutEl;
      const activeHandle = isIn ? trInHandle : trOutHandle;
      let moved = false;

      const onMove = (ev: PointerEvent) => {
        const dx = ev.clientX - startX;
        if (!moved && Math.abs(dx) < 2) return;
        if (!moved) {
          moved = true;
          bar.classList.add("dragging-tr");
          activeRamp.classList.add("dragging");
          activeHandle.classList.add("dragging");
        }
        const rect = bar.getBoundingClientRect();
        const deltaMs = (dx / Math.max(1, rect.width)) * durMs;
        const rawMs = isIn ? startMs + deltaMs : startMs - deltaMs;
        const otherMs = isIn ? outMs : inMs;
        const maxAllowed = Math.min(10_000, Math.max(0, Math.min(durMs * 0.85, durMs - otherMs)));
        const step = ev.shiftKey ? 100 : 10;

        let nextMs = 0;
        if (rawMs >= 40 && maxAllowed >= 50) {
          const snapped = Math.round(rawMs / step) * step;
          nextMs = Math.max(50, Math.min(Math.floor(maxAllowed), snapped));
        }

        if (isIn) {
          inMs = nextMs;
          if (inMs > 0 && inKind === "none") inKind = "cross_dissolve";
        } else {
          outMs = nextMs;
          if (outMs > 0 && outKind === "none") outKind = "cross_dissolve";
        }
        renderRamps();

        const side = isIn ? "In" : "Out";
        const kLbl = transitionKindLabel(isIn ? inKind : outKind);
        cb.showHud(
          ev.clientX,
          ev.clientY,
          nextMs > 0
            ? `Transition ${side} (${kLbl}): ${nextMs} ms (${(nextMs / 1000).toFixed(2)}s)`
            : `Transition ${side}: Aus (0 ms)`,
        );
      };

      const onUp = (ev: PointerEvent) => {
        el.removeEventListener("pointermove", onMove);
        el.removeEventListener("pointerup", onUp);
        el.removeEventListener("pointercancel", onUp);
        bar.classList.remove("dragging-tr");
        activeRamp.classList.remove("dragging");
        activeHandle.classList.remove("dragging");
        cb.hideHud();
        try {
          el.releasePointerCapture(ev.pointerId);
        } catch {
          // ignore
        }
        const finalMs = isIn ? inMs : outMs;
        if (moved && finalMs !== startMs) {
          void commitTransition(isIn, finalMs, isIn ? inKind : outKind);
        }
      };

      el.addEventListener("pointermove", onMove);
      el.addEventListener("pointerup", onUp);
      el.addEventListener("pointercancel", onUp);
    });

    el.addEventListener("contextmenu", (e) => {
      if (cb.isBladeMode()) return;
      const cur = isIn ? inMs : outMs;
      if (cur <= 0) return;
      e.preventDefault();
      e.stopPropagation();
      if (isIn) inMs = 0;
      else outMs = 0;
      renderRamps();
      void commitTransition(isIn, 0, "none");
    });

    el.addEventListener("dblclick", (e) => {
      if (cb.isBladeMode()) return;
      e.preventDefault();
      e.stopPropagation();
      if (isIn) {
        if (inMs <= 0) {
          inMs = Math.min(500, Math.max(50, Math.floor(Math.min(durMs * 0.45, durMs - outMs))));
          inKind = "cross_dissolve";
        } else {
          inKind = nextTransitionKind(inKind);
        }
        renderRamps();
        void commitTransition(true, inMs, inKind);
      } else {
        if (outMs <= 0) {
          outMs = Math.min(500, Math.max(50, Math.floor(Math.min(durMs * 0.45, durMs - inMs))));
          outKind = "cross_dissolve";
        } else {
          outKind = nextTransitionKind(outKind);
        }
        renderRamps();
        void commitTransition(false, outMs, outKind);
      }
    });
  };

  bindInteractive(trInEl, true);
  bindInteractive(trInHandle, true);
  bindInteractive(trOutEl, false);
  bindInteractive(trOutHandle, false);

  renderRamps();
  bar.append(trInEl, trOutEl, trInHandle, trOutHandle);
}
