// AetherCut Studio — Deliver Export Presets (incl. 9:16 Reels/Shorts), Sidecar SRT/VTT/Chapters
// & Multi-Cam Auto-Sync (VAD + GCC-PHAT + RANSAC) UI Controller.

export interface DeliverPresetSpec {
  id: string;
  label: string;
  width: number | null;
  height: number | null;
  fps: number | null;
  videoBitrateMbps: number;
  audioBitrateKbps: number;
  reframe: "cover" | "fit" | "stretch";
  suffix: string;
}

export const DELIVER_PRESETS: DeliverPresetSpec[] = [
  {
    id: "project",
    label: "Projekt-Standard (Canvas)",
    width: null,
    height: null,
    fps: null,
    videoBitrateMbps: 8,
    audioBitrateKbps: 192,
    reframe: "cover",
    suffix: "",
  },
  {
    id: "youtube_1080p",
    label: "YouTube / Web 1080p (16:9)",
    width: 1920,
    height: 1080,
    fps: 30,
    videoBitrateMbps: 8,
    audioBitrateKbps: 192,
    reframe: "cover",
    suffix: "_1080p",
  },
  {
    id: "youtube_4k",
    label: "YouTube 4K UHD (16:9)",
    width: 3840,
    height: 2160,
    fps: 30,
    videoBitrateMbps: 25,
    audioBitrateKbps: 320,
    reframe: "cover",
    suffix: "_4k",
  },
  {
    id: "reels_9x16",
    label: "Reels / Shorts / TikTok (9:16)",
    width: 1080,
    height: 1920,
    fps: 30,
    videoBitrateMbps: 10,
    audioBitrateKbps: 192,
    reframe: "cover",
    suffix: "_9x16",
  },
  {
    id: "square_1x1",
    label: "Social Feed / LinkedIn (1:1)",
    width: 1080,
    height: 1080,
    fps: 30,
    videoBitrateMbps: 8,
    audioBitrateKbps: 192,
    reframe: "cover",
    suffix: "_1x1",
  },
  {
    id: "web_720p",
    label: "LMS / Schnell 720p (16:9)",
    width: 1280,
    height: 720,
    fps: 30,
    videoBitrateMbps: 4,
    audioBitrateKbps: 128,
    reframe: "cover",
    suffix: "_720p",
  },
];

export interface SyncAssetInfo {
  id: string;
  path: string;
  kind: string;
  duration_ticks: number;
}

interface SyncAnalyzeResult {
  start_offset_sec: number;
  start_offset_ms: number;
  start_offset_ticks: number;
  drift_ppm: number;
  confidence: number;
  window_matches: number;
  low_confidence: boolean;
}

export interface DeliverSyncHooks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  getToken: () => string;
  getProjectCanvas: () => { width: number; height: number; fps: number; durationSec: number };
  getAssets: () => SyncAssetInfo[];
  getMarkerCount: () => number;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  setStatusHint: (msg: string) => void;
}

export interface ExportStartPayload {
  filename: string;
  video_bitrate_mbps: number;
  audio_bitrate_kbps: number;
  preset: string;
  width?: number;
  height?: number;
  fps_num?: number;
  fps_den?: number;
  reframe_mode: string;
}

export interface DeliverSyncController {
  syncProjectContext: () => void;
  resetProjectState: () => void;
  getExportStartPayload: (filename: string, videoMbps: number, audioKbps: number) => ExportStartPayload;
}

export function initDeliverAndSync(hooks: DeliverSyncHooks): DeliverSyncController {
  // --- Deliver Presets & Sidecar Controls ---
  const presetSel = document.getElementById("exp-preset") as HTMLSelectElement | null;
  const reframeSel = document.getElementById("exp-reframe") as HTMLSelectElement | null;
  const bitrateSel = document.getElementById("exp-bitrate") as HTMLSelectElement | null;
  const audioSel = document.getElementById("exp-audio-bitrate") as HTMLSelectElement | null;
  const specSummaryEl = document.getElementById("exp-spec-summary");
  const filenameInp = document.getElementById("exp-filename") as HTMLInputElement | null;
  const sidecarAssetSel = document.getElementById("exp-sidecar-asset") as HTMLSelectElement | null;
  const sidecarMetaEl = document.getElementById("exp-sidecar-meta");
  const btnSidecarSrt = document.getElementById("btn-exp-srt") as HTMLButtonElement | null;
  const btnSidecarVtt = document.getElementById("btn-exp-vtt") as HTMLButtonElement | null;
  const btnSidecarChapTxt = document.getElementById("btn-exp-chap-txt") as HTMLButtonElement | null;
  const btnSidecarChapJson = document.getElementById("btn-exp-chap-json") as HTMLButtonElement | null;
  const btnSidecarAll = document.getElementById("btn-exp-sidecars-all") as HTMLButtonElement | null;

  // --- Multi-Cam Sync Controls ---
  const syncRefSel = document.getElementById("sync-ref-asset") as HTMLSelectElement | null;
  const syncTgtSel = document.getElementById("sync-tgt-asset") as HTMLSelectElement | null;
  const btnSyncAnalyze = document.getElementById("btn-sync-analyze") as HTMLButtonElement | null;
  const btnSyncApply = document.getElementById("btn-sync-apply") as HTMLButtonElement | null;
  const syncResultBox = document.getElementById("sync-result-box");
  const syncStatusEl = document.getElementById("sync-status-hint");

  let lastSync: { refId: string; tgtId: string; res: SyncAnalyzeResult } | null = null;
  let syncBusy = false;
  let syncEpoch = 0;

  function activePreset(): DeliverPresetSpec {
    const id = presetSel?.value ?? "project";
    return DELIVER_PRESETS.find((p) => p.id === id) ?? DELIVER_PRESETS[0];
  }

  function updateDeliverSpecSummary() {
    if (!specSummaryEl) return;
    const p = activePreset();
    const cv = hooks.getProjectCanvas();
    const w = p.width ?? cv.width;
    const h = p.height ?? cv.height;
    const fps = p.fps ?? cv.fps;
    const fpsStr = Number.isInteger(fps) ? String(fps) : fps.toFixed(2);
    const aspect =
      w === 1080 && h === 1920
        ? "9:16"
        : w === h
          ? "1:1"
          : `${(w / Math.max(1, h)).toFixed(2)}:1`;
    specSummaryEl.textContent = `${w}×${h} (${aspect}) · ${fpsStr} fps · ${cv.durationSec.toFixed(1)}s`;
  }

  presetSel?.addEventListener("change", () => {
    const p = activePreset();
    if (reframeSel) reframeSel.value = p.reframe;
    if (bitrateSel) {
      const targetVal = String(p.videoBitrateMbps);
      if (Array.from(bitrateSel.options).some((o) => o.value === targetVal)) {
        bitrateSel.value = targetVal;
      }
    }
    if (audioSel) {
      const targetVal = String(p.audioBitrateKbps);
      if (Array.from(audioSel.options).some((o) => o.value === targetVal)) {
        audioSel.value = targetVal;
      }
    }
    if (filenameInp) {
      const cur = filenameInp.value.trim() || "aethercut_export.mp4";
      let stem = cur.replace(/\.mp4$/i, "");
      for (const spec of DELIVER_PRESETS) {
        if (spec.suffix && stem.endsWith(spec.suffix)) {
          stem = stem.slice(0, -spec.suffix.length);
          break;
        }
      }
      filenameInp.value = `${stem}${p.suffix}.mp4`;
    }
    updateDeliverSpecSummary();
  });

  async function downloadWithAuth(url: string, fallbackName: string) {
    try {
      const token = hooks.getToken();
      const res = await fetch(url, {
        headers: token ? { "X-AetherCut-Token": token } : {},
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
      const text = await res.text();
      const mime = res.headers.get("content-type") ?? "text/plain;charset=utf-8";
      const blob = new Blob([text], { type: mime });
      const objUrl = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = objUrl;
      a.download = fallbackName;
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(objUrl), 4000);
      hooks.setStatusHint(`Heruntergeladen: ${fallbackName}`);
    } catch (err) {
      if (sidecarMetaEl) sidecarMetaEl.textContent = `Export-Fehler: ${String(err)}`;
      hooks.setStatusHint(`Sidecar-Fehler: ${String(err)}`);
    }
  }

  btnSidecarSrt?.addEventListener("click", () => {
    const aid = sidecarAssetSel?.value ?? "";
    if (!aid) {
      if (sidecarMetaEl) sidecarMetaEl.textContent = "Bitte zuerst im Tab „Untertitel“ ein Asset transkribieren.";
      return;
    }
    void downloadWithAuth(
      `/api/transcript/download?asset_id=${encodeURIComponent(aid)}&format=srt`,
      `${aid}.srt`,
    );
  });

  btnSidecarVtt?.addEventListener("click", () => {
    const aid = sidecarAssetSel?.value ?? "";
    if (!aid) {
      if (sidecarMetaEl) sidecarMetaEl.textContent = "Bitte zuerst im Tab „Untertitel“ ein Asset transkribieren.";
      return;
    }
    void downloadWithAuth(
      `/api/transcript/download?asset_id=${encodeURIComponent(aid)}&format=vtt`,
      `${aid}.vtt`,
    );
  });

  btnSidecarChapTxt?.addEventListener("click", () => {
    void downloadWithAuth("/api/export/chapters?format=txt", "chapters_youtube.txt");
  });

  btnSidecarChapJson?.addEventListener("click", () => {
    void downloadWithAuth("/api/export/chapters?format=json", "chapters_lms.json");
  });

  btnSidecarAll?.addEventListener("click", async () => {
    if (!btnSidecarAll) return;
    btnSidecarAll.disabled = true;
    try {
      const stem = (filenameInp?.value.trim() || "aethercut_export").replace(/\.mp4$/i, "");
      const aid = sidecarAssetSel?.value || null;
      const res = await hooks.fetchJson<{
        srt_path: string;
        vtt_path: string;
        chapters_txt_path: string;
        cue_count: number;
        chapter_count: number;
      }>("/api/export/sidecars", {
        method: "POST",
        body: JSON.stringify({ stem, asset_id: aid }),
      });
      const msg = `Gespeichert in exports/ ✓ (${res.cue_count} Untertitel-Cues · ${res.chapter_count} Kapitel)`;
      if (sidecarMetaEl) sidecarMetaEl.textContent = msg;
      hooks.setStatusHint(msg);
    } catch (err) {
      if (sidecarMetaEl) sidecarMetaEl.textContent = `Fehler: ${String(err)}`;
    } finally {
      btnSidecarAll.disabled = false;
    }
  });

  // --- Multi-Cam Auto-Sync ---
  function renderSyncResult() {
    if (!syncResultBox) return;
    syncResultBox.innerHTML = "";
    if (!lastSync) {
      const hint = document.createElement("div");
      hint.className = "empty-hint";
      hint.textContent = "Wähle Kamera-Referenz und Ziel-Spur (z. B. externes Mikro oder Cam B) und starte die VAD + GCC-PHAT + RANSAC Analyse.";
      syncResultBox.appendChild(hint);
      if (btnSyncApply) btnSyncApply.disabled = true;
      return;
    }

    const r = lastSync.res;
    const card = document.createElement("div");
    card.className = `sync-res-card ${r.low_confidence ? "warn" : "ok"}`;

    const badge = document.createElement("div");
    badge.className = "sync-res-hdr";
    const lbl = document.createElement("strong");
    lbl.textContent = `${lastSync.tgtId} → ${lastSync.refId}`;
    const pill = document.createElement("span");
    pill.className = `cap-mini-tag ${r.low_confidence ? "warn" : "ok"}`;
    pill.textContent = r.low_confidence
      ? `⚠ Niedrige Konfidenz (SNR ${r.confidence.toFixed(1)})`
      : `✓ Sync sicher (SNR ${r.confidence.toFixed(1)})`;
    badge.appendChild(lbl);
    badge.appendChild(pill);
    card.appendChild(badge);

    const kv = document.createElement("div");
    kv.className = "kv-grid";
    const rows: Array<[string, string]> = [
      ["Start-Offset", `${r.start_offset_ms >= 0 ? "+" : ""}${r.start_offset_ms.toFixed(1)} ms (${r.start_offset_sec.toFixed(4)} s)`],
      ["Clock-Drift", `${r.drift_ppm >= 0 ? "+" : ""}${r.drift_ppm.toFixed(1)} ppm`],
      ["RANSAC-Fenster", `${r.window_matches} aktive Sprachfenster`],
    ];
    for (const [k, v] of rows) {
      const ks = document.createElement("span");
      ks.className = "k";
      ks.textContent = k;
      const vs = document.createElement("span");
      vs.className = "v mono";
      vs.textContent = v;
      kv.appendChild(ks);
      kv.appendChild(vs);
    }
    card.appendChild(kv);
    syncResultBox.appendChild(card);

    if (btnSyncApply) {
      btnSyncApply.disabled =
        syncBusy || syncRefSel?.value !== lastSync.refId || syncTgtSel?.value !== lastSync.tgtId;
    }
  }

  function updateSyncButtons() {
    const refId = syncRefSel?.value ?? "";
    const tgtId = syncTgtSel?.value ?? "";
    const pairOk = refId.length > 0 && tgtId.length > 0 && refId !== tgtId;
    if (btnSyncAnalyze) btnSyncAnalyze.disabled = syncBusy || !pairOk;
    if (btnSyncApply) {
      btnSyncApply.disabled =
        syncBusy || !lastSync || lastSync.refId !== refId || lastSync.tgtId !== tgtId;
    }
  }

  syncRefSel?.addEventListener("change", updateSyncButtons);
  syncTgtSel?.addEventListener("change", updateSyncButtons);

  btnSyncAnalyze?.addEventListener("click", async () => {
    const refId = syncRefSel?.value ?? "";
    const tgtId = syncTgtSel?.value ?? "";
    if (!refId || !tgtId || refId === tgtId || syncBusy) return;
    const epoch = syncEpoch;
    syncBusy = true;
    updateSyncButtons();
    if (syncStatusEl) syncStatusEl.textContent = "Analysiere Audio-Korrelation (VAD + GCC-PHAT + RANSAC)…";
    try {
      const res = await hooks.fetchJson<SyncAnalyzeResult>("/api/sync/analyze", {
        method: "POST",
        body: JSON.stringify({ ref_asset_id: refId, target_asset_id: tgtId }),
      });
      if (epoch !== syncEpoch) return;
      lastSync = { refId, tgtId, res };
      renderSyncResult();
      const msg = `Auto-Sync gefunden: ${res.start_offset_ms >= 0 ? "+" : ""}${res.start_offset_ms.toFixed(1)} ms · Drift ${res.drift_ppm.toFixed(1)} ppm`;
      if (syncStatusEl) syncStatusEl.textContent = msg;
      hooks.setStatusHint(msg);
    } catch (err) {
      if (epoch !== syncEpoch) return;
      if (syncStatusEl) syncStatusEl.textContent = `Sync-Fehler: ${String(err)}`;
      hooks.setStatusHint(`Sync-Fehler: ${String(err)}`);
    } finally {
      syncBusy = false;
      updateSyncButtons();
    }
  });

  btnSyncApply?.addEventListener("click", async () => {
    if (!lastSync || syncBusy) return;
    const epoch = syncEpoch;
    const snap = lastSync;
    syncBusy = true;
    updateSyncButtons();
    if (syncStatusEl) syncStatusEl.textContent = "Richte Ziel-Clip synchron auf Timeline aus…";
    try {
      const out = await hooks.fetchJson<{ track_id: string; clip_id: string; timeline_start: number }>(
        "/api/sync/apply",
        {
          method: "POST",
          body: JSON.stringify({
            ref_asset_id: snap.refId,
            target_asset_id: snap.tgtId,
            start_offset_ticks: snap.res.start_offset_ticks,
            drift_ppm: snap.res.drift_ppm,
          }),
        },
      );
      if (epoch !== syncEpoch) return;
      await hooks.refreshState();
      await hooks.refreshAudioMix();
      const msg = `Synchronisiert ✓ (${out.clip_id} auf Spur ${out.track_id}, Drift ${snap.res.drift_ppm.toFixed(1)} ppm, Ctrl+Z rückgängig)`;
      if (syncStatusEl) syncStatusEl.textContent = msg;
      hooks.setStatusHint(msg);
    } catch (err) {
      if (epoch !== syncEpoch) return;
      if (syncStatusEl) syncStatusEl.textContent = `Anwenden fehlgeschlagen: ${String(err)}`;
    } finally {
      syncBusy = false;
      updateSyncButtons();
    }
  });

  function resetProjectState() {
    syncEpoch++;
    lastSync = null;
    if (syncStatusEl) {
      syncStatusEl.textContent = "Erkennt Start-Offset (< 2 ms) & Clock-Drift (ppm) vollautomatisch.";
    }
    if (sidecarMetaEl) {
      sidecarMetaEl.textContent = `${hooks.getMarkerCount()} Kapitelmarker im Projekt`;
    }
    renderSyncResult();
    updateSyncButtons();
  }

  function syncProjectContext() {
    updateDeliverSpecSummary();
    const assets = hooks.getAssets().filter((a) => a.kind === "video" || a.kind === "audio");
    const markerCount = hooks.getMarkerCount();
    if (sidecarMetaEl) {
      sidecarMetaEl.textContent = `${markerCount} Kapitelmarker im Projekt · ${assets.length} Audio/Video-Asset(s)`;
    }
    if (
      lastSync &&
      (!assets.some((a) => a.id === lastSync!.refId) || !assets.some((a) => a.id === lastSync!.tgtId))
    ) {
      lastSync = null;
    }

    const populateSelect = (sel: HTMLSelectElement | null, fallbackIndex: number) => {
      if (!sel) return;
      const prev = sel.value;
      sel.innerHTML = "";
      if (assets.length === 0) {
        const o = document.createElement("option");
        o.value = "";
        o.textContent = "Kein Video-/Audio-Asset";
        sel.appendChild(o);
        return;
      }
      for (const a of assets) {
        const o = document.createElement("option");
        o.value = a.id;
        const base = a.path.split(/[\\/]/).pop() ?? a.id;
        o.textContent = `${a.id} · ${base}`;
        sel.appendChild(o);
      }
      if (prev && assets.some((a) => a.id === prev)) {
        sel.value = prev;
      } else {
        sel.value = assets[Math.min(fallbackIndex, assets.length - 1)].id;
      }
    };

    populateSelect(sidecarAssetSel, 0);
    populateSelect(syncRefSel, 0);
    populateSelect(syncTgtSel, 1);
    updateSyncButtons();
    renderSyncResult();
  }

  function getExportStartPayload(
    filename: string,
    videoMbps: number,
    audioKbps: number,
  ): ExportStartPayload {
    const p = activePreset();
    const reframe = reframeSel?.value || p.reframe;
    const payload: ExportStartPayload = {
      filename: filename.trim() || "aethercut_export.mp4",
      video_bitrate_mbps: videoMbps,
      audio_bitrate_kbps: audioKbps,
      preset: p.id,
      reframe_mode: reframe,
    };
    if (p.width && p.height) {
      payload.width = p.width;
      payload.height = p.height;
    }
    if (p.fps) {
      payload.fps_num = p.fps;
      payload.fps_den = 1;
    }
    return payload;
  }

  return {
    syncProjectContext,
    resetProjectState,
    getExportStartPayload,
  };
}
