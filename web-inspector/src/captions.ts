// AetherCut Studio — Live Transcription, Auto-Subtitles (SRT/WebVTT + Karaoke) & Retake/Silence Auto-Cut

export interface TranscriptWord {
  id: string;
  text: string;
  start_tick: number;
  end_tick: number;
  confidence: number;
  is_filler: boolean;
}

export interface TranscriptSegment {
  id: string;
  start_tick: number;
  end_tick: number;
  text: string;
  words: TranscriptWord[];
  speaker_id: string | null;
}

export interface Transcript {
  asset_id: string;
  language: string;
  provider: string;
  segments: TranscriptSegment[];
}

export interface RetakeGroup {
  group_id: string;
  segment_ids: string[];
  recommended_keep_id: string;
  drop_segment_ids: string[];
  similarity_score: number;
}

export interface WhisperRuntimeInfo {
  whisper_compiled: boolean;
  whisper_model_installed: boolean;
  silero_vad_installed: boolean;
  active_engine: string;
  models_dir: string;
  default_language: string;
  max_subtitle_cps: number;
}

interface TranscriptApiPayload {
  transcript: Transcript | null;
  retakes: RetakeGroup[];
  cue_count: number;
  runtime?: WhisperRuntimeInfo;
}

export interface CaptionAssetSummary {
  id: string;
  path: string;
  kind: string;
  duration_ticks: number;
  audio_sample_rate?: number | null;
}

export interface CaptionsStudioHooks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  getToken: () => string;
  getAssets: () => CaptionAssetSummary[];
  getSelectedAssetId: () => string | null;
  seekPlayhead: (tick: number) => void;
  formatTc: (tick: number) => string;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  openAdminModels: () => void;
  setStatusHint: (msg: string) => void;
}

export interface CaptionsStudioController {
  syncAssets: (assets: CaptionAssetSummary[], preferredAssetId?: string | null) => void;
  refreshActive: () => Promise<void>;
}

const TICKS_PER_SEC = 7_056_000_000;

export function initCaptionsStudio(hooks: CaptionsStudioHooks): CaptionsStudioController {
  const assetSel = document.getElementById("cap-asset-select") as HTMLSelectElement | null;
  const langSel = document.getElementById("cap-lang-select") as HTMLSelectElement | null;
  const btnRun = document.getElementById("btn-cap-transcribe") as HTMLButtonElement | null;
  const btnSave = document.getElementById("btn-cap-save") as HTMLButtonElement | null;
  const btnSrt = document.getElementById("btn-cap-srt") as HTMLButtonElement | null;
  const btnVtt = document.getElementById("btn-cap-vtt") as HTMLButtonElement | null;
  const btnKaraoke = document.getElementById("btn-cap-karaoke") as HTMLButtonElement | null;
  const btnCutRetakes = document.getElementById("btn-cap-cut-retakes") as HTMLButtonElement | null;
  const btnCutSilence = document.getElementById("btn-cap-remove-silences") as HTMLButtonElement | null;
  const btnOpenAdmin = document.getElementById("btn-cap-open-admin") as HTMLButtonElement | null;
  const hlColor = document.getElementById("cap-karaoke-color") as HTMLInputElement | null;
  const maxWordsInp = document.getElementById("cap-max-words") as HTMLInputElement | null;
  const padMsInp = document.getElementById("cap-pad-ms") as HTMLInputElement | null;
  const punchChk = document.getElementById("cap-micro-punch") as HTMLInputElement | null;
  const runtimeBadge = document.getElementById("cap-runtime-badge");
  const statsEl = document.getElementById("cap-stats-line");
  const statusEl = document.getElementById("cap-status-hint");
  const listEl = document.getElementById("cap-segments-list");

  let activeAssetId = "";
  let currentTranscript: Transcript | null = null;
  let currentRetakes: RetakeGroup[] = [];
  let droppedSegmentIds = new Set<string>();
  let transcriptDirty = false;
  let busy = false;
  let loadSeq = 0;

  function parseNonNegInt(inp: HTMLInputElement | null, fallback: number, min: number, max: number): number {
    if (!inp) return fallback;
    const raw = Number(inp.value);
    if (!Number.isFinite(raw)) return fallback;
    return Math.max(min, Math.min(max, Math.round(raw)));
  }

  function setLocalStatus(msg: string) {
    if (statusEl) statusEl.textContent = msg;
    hooks.setStatusHint(msg);
  }

  function updateButtons() {
    const hasAsset = activeAssetId.length > 0;
    const hasTr = currentTranscript !== null && currentTranscript.segments.length > 0;
    if (assetSel) assetSel.disabled = busy;
    if (btnRun) btnRun.disabled = busy || !hasAsset;
    if (btnSave) btnSave.disabled = busy || !hasTr || !transcriptDirty;
    if (btnSrt) btnSrt.disabled = busy || !hasTr;
    if (btnVtt) btnVtt.disabled = busy || !hasTr;
    if (btnKaraoke) btnKaraoke.disabled = busy || !hasTr;
    if (btnCutRetakes) btnCutRetakes.disabled = busy || !hasTr;
    if (btnCutSilence) btnCutSilence.disabled = busy || !hasAsset;
  }

  function renderRuntime(rt?: WhisperRuntimeInfo) {
    if (!runtimeBadge || !rt) return;
    if (rt.whisper_compiled && rt.whisper_model_installed) {
      runtimeBadge.textContent = "Whisper Large-v3-Turbo (Lokal ✓)";
      runtimeBadge.className = "cap-rt-badge ok";
    } else if (rt.whisper_model_installed) {
      runtimeBadge.textContent = "Whisper-Gewicht bereit · VAD-Segmenter aktiv";
      runtimeBadge.className = "cap-rt-badge warn";
    } else {
      runtimeBadge.textContent = "VAD-Fallback · Whisper im Admin ladbar";
      runtimeBadge.className = "cap-rt-badge warn";
    }
  }

  function buildRetakeLookup(): Map<string, { is_recommended: boolean }> {
    const map = new Map<string, { is_recommended: boolean }>();
    for (const grp of currentRetakes) {
      map.set(grp.recommended_keep_id, { is_recommended: true });
      for (const dropId of grp.drop_segment_ids) {
        map.set(dropId, { is_recommended: false });
      }
    }
    return map;
  }

  function renderTranscriptList() {
    if (!listEl) return;
    listEl.innerHTML = "";

    if (!currentTranscript || currentTranscript.segments.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-hint";
      empty.textContent = activeAssetId
        ? "Noch kein Transkript für dieses Asset. Klicke auf „Live transkribieren“."
        : "Importiere zuerst ein Video- oder Audio-Asset im Media Pool.";
      listEl.appendChild(empty);
      if (statsEl) statsEl.textContent = "0 Segmente · 0 Wörter · 0 Retakes";
      updateButtons();
      return;
    }

    const retakeMap = buildRetakeLookup();
    let wordCount = 0;
    let fillerCount = 0;
    let retakeDropCount = 0;

    for (const seg of currentTranscript.segments) {
      wordCount += seg.words.length;
      for (const w of seg.words) {
        if (w.is_filler) fillerCount++;
      }
      const rk = retakeMap.get(seg.id);
      const isDropped = droppedSegmentIds.has(seg.id);
      if (isDropped) retakeDropCount++;

      const row = document.createElement("div");
      row.className = `cap-seg-row ${isDropped ? "dropped" : ""} ${rk ? (rk.is_recommended ? "retake-keep" : "retake-drop") : ""}`;

      const top = document.createElement("div");
      top.className = "cap-seg-top";

      const leftMeta = document.createElement("div");
      leftMeta.className = "cap-seg-meta";

      const dropLbl = document.createElement("label");
      dropLbl.className = "cap-drop-chk";
      dropLbl.title = "Beim Retake-Schnitt verwerfen";
      const chk = document.createElement("input");
      chk.type = "checkbox";
      chk.checked = isDropped;
      chk.addEventListener("change", () => {
        if (chk.checked) droppedSegmentIds.add(seg.id);
        else droppedSegmentIds.delete(seg.id);
        renderTranscriptList();
      });
      dropLbl.appendChild(chk);
      dropLbl.appendChild(document.createTextNode("✕"));
      leftMeta.appendChild(dropLbl);

      const tcBtn = document.createElement("button");
      tcBtn.className = "cap-tc-btn mono";
      tcBtn.textContent = `${hooks.formatTc(seg.start_tick)} → ${hooks.formatTc(seg.end_tick)}`;
      tcBtn.title = "Playhead an diese Stelle setzen";
      tcBtn.addEventListener("click", () => hooks.seekPlayhead(seg.start_tick));
      leftMeta.appendChild(tcBtn);

      top.appendChild(leftMeta);

      const badges = document.createElement("div");
      badges.className = "cap-seg-badges";

      const durSec = Math.max(0.1, (seg.end_tick - seg.start_tick) / TICKS_PER_SEC);
      const cps = seg.text.trim().length / durSec;
      const cpsTag = document.createElement("span");
      cpsTag.className = `cap-mini-tag ${cps > 22 ? "warn" : ""}`;
      cpsTag.textContent = `${cps.toFixed(1)} Z/s`;
      badges.appendChild(cpsTag);

      if (rk) {
        const rkTag = document.createElement("span");
        rkTag.className = `cap-mini-tag ${rk.is_recommended ? "ok" : "danger"}`;
        rkTag.textContent = rk.is_recommended ? "Retake ✓" : "Retake ✕";
        badges.appendChild(rkTag);
      }
      top.appendChild(badges);
      row.appendChild(top);

      // Editable segment text
      const textInp = document.createElement("input");
      textInp.type = "text";
      textInp.className = "studio-text-input cap-seg-input";
      textInp.value = seg.text;
      textInp.addEventListener("input", () => {
        seg.text = textInp.value;
        const tokens = textInp.value.trim().split(/\s+/).filter(Boolean);
        const span = Math.max(1, seg.end_tick - seg.start_tick);
        seg.words = tokens.map((tok, wi) => ({
          id: `${seg.id}_w${wi}`,
          text: tok,
          start_tick: seg.start_tick + Math.floor((span * wi) / Math.max(1, tokens.length)),
          end_tick: seg.start_tick + Math.floor((span * (wi + 1)) / Math.max(1, tokens.length)),
          confidence: 0.95,
          is_filler: /^(ähm|äh|hm|hmm|mhm|öhm|öh|um|uh|uhm|er|erm)$/i.test(
            tok.replace(/[^\p{L}]/gu, ""),
          ),
        }));
        transcriptDirty = true;
        updateButtons();
      });
      row.appendChild(textInp);

      // Word chips (click jumps directly to exact word timestamp!)
      if (seg.words.length > 0) {
        const wordsWrap = document.createElement("div");
        wordsWrap.className = "cap-word-chips";
        for (const w of seg.words) {
          const wb = document.createElement("button");
          wb.className = `cap-word-chip ${w.is_filler ? "filler" : ""}`;
          wb.textContent = w.text;
          wb.title = `${hooks.formatTc(w.start_tick)} · Konfidenz ${Math.round(w.confidence * 100)}%${w.is_filler ? " · Füllwort" : ""}`;
          wb.addEventListener("click", () => hooks.seekPlayhead(w.start_tick));
          wordsWrap.appendChild(wb);
        }
        row.appendChild(wordsWrap);
      }

      listEl.appendChild(row);
    }

    if (statsEl) {
      statsEl.textContent =
        `${currentTranscript.segments.length} Segmente · ${wordCount} Wörter · ${fillerCount} Füllwörter · ${retakeDropCount} markiert · Engine: ${currentTranscript.provider}`;
    }
    updateButtons();
  }

  function applyPayload(data: TranscriptApiPayload, preserveDrops = false) {
    const prevDrops = preserveDrops ? new Set(droppedSegmentIds) : null;
    currentTranscript = data.transcript;
    currentRetakes = data.retakes ?? [];
    transcriptDirty = false;
    if (prevDrops) {
      const validIds = new Set((currentTranscript?.segments ?? []).map((s) => s.id));
      droppedSegmentIds = new Set(Array.from(prevDrops).filter((id) => validIds.has(id)));
    } else {
      droppedSegmentIds = new Set<string>();
      for (const grp of currentRetakes) {
        for (const dropId of grp.drop_segment_ids) {
          droppedSegmentIds.add(dropId);
        }
      }
    }
    renderRuntime(data.runtime);
    renderTranscriptList();
  }

  async function loadTranscript(assetId: string) {
    const seq = ++loadSeq;
    if (!assetId) {
      currentTranscript = null;
      currentRetakes = [];
      renderTranscriptList();
      return;
    }
    try {
      const data = await hooks.fetchJson<TranscriptApiPayload>(
        `/api/transcript?asset_id=${encodeURIComponent(assetId)}`,
      );
      if (seq !== loadSeq || assetId !== activeAssetId) return;
      applyPayload(data, false);
    } catch (err) {
      if (seq !== loadSeq || assetId !== activeAssetId) return;
      setLocalStatus(`Transkript-Ladefehler: ${String(err)}`);
    }
  }

  async function runTranscribe() {
    if (!activeAssetId || busy) return;
    const reqAssetId = activeAssetId;
    const seq = ++loadSeq;
    busy = true;
    updateButtons();
    setLocalStatus("Transkribiere Audio (VRAM-sequenziert)…");
    try {
      const language = langSel?.value ?? "de";
      const data = await hooks.fetchJson<TranscriptApiPayload>("/api/transcript/run", {
        method: "POST",
        body: JSON.stringify({ asset_id: reqAssetId, language }),
      });
      if (seq !== loadSeq || reqAssetId !== activeAssetId) return;
      applyPayload(data, false);
      setLocalStatus(
        `Transkription fertig: ${data.transcript?.segments.length ?? 0} Segmente (${data.transcript?.provider ?? "?"}).`,
      );
    } catch (err) {
      setLocalStatus(`Transkriptionsfehler: ${String(err)}`);
    } finally {
      busy = false;
      updateButtons();
    }
  }

  async function saveEdits(preserveDrops = false): Promise<boolean> {
    if (!currentTranscript || busy) return false;
    busy = true;
    updateButtons();
    try {
      const data = await hooks.fetchJson<TranscriptApiPayload>("/api/transcript/update", {
        method: "POST",
        body: JSON.stringify({ transcript: currentTranscript }),
      });
      applyPayload(data, preserveDrops);
      setLocalStatus("Untertitel-Änderungen gespeichert ✓");
      return true;
    } catch (err) {
      setLocalStatus(`Speicherfehler: ${String(err)}`);
      return false;
    } finally {
      busy = false;
      updateButtons();
    }
  }

  async function downloadSubtitles(format: "srt" | "vtt") {
    if (!activeAssetId || !currentTranscript) return;
    if (transcriptDirty && !(await saveEdits(true))) return;
    const maxWords = parseNonNegInt(maxWordsInp, 7, 1, 14);
    try {
      const token = hooks.getToken();
      const res = await fetch(
        `/api/transcript/download?asset_id=${encodeURIComponent(activeAssetId)}&format=${format}&max_words=${maxWords}`,
        { headers: token ? { "X-AetherCut-Token": token } : {} },
      );
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
      const text = await res.text();
      const blob = new Blob([text], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${activeAssetId}.${format}`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 4000);
      setLocalStatus(`${format.toUpperCase()}-Datei heruntergeladen ✓`);
    } catch (err) {
      setLocalStatus(`Export-Fehler: ${String(err)}`);
    }
  }

  async function applyKaraoke() {
    if (!activeAssetId || !currentTranscript || busy) return;
    if (transcriptDirty && !(await saveEdits(true))) return;
    busy = true;
    updateButtons();
    setLocalStatus("Rendere native Karaoke-Wort-Untertitel auf Timeline…");
    try {
      const highlightHex = hlColor?.value ?? "#F59E0B";
      const maxWords = parseNonNegInt(maxWordsInp, 7, 1, 12);
      const res = await hooks.fetchJson<{ word_clip_count: number; cue_count: number }>(
        "/api/transcript/karaoke",
        {
          method: "POST",
          body: JSON.stringify({
            asset_id: activeAssetId,
            highlight_hex: highlightHex,
            max_words: maxWords,
          }),
        },
      );
      await hooks.refreshState();
      setLocalStatus(
        `Karaoke-Spur erstellt ✓ (${res.word_clip_count} Wort-Overlays in ${res.cue_count} Cues, Ctrl+Z rückgängig).`,
      );
    } catch (err) {
      setLocalStatus(`Karaoke-Fehler: ${String(err)}`);
    } finally {
      busy = false;
      updateButtons();
    }
  }

  async function cutRetakes() {
    if (!activeAssetId || !currentTranscript || busy) return;
    if (transcriptDirty && !(await saveEdits(true))) return;
    const dropIds = Array.from(droppedSegmentIds);
    if (dropIds.length === 0) {
      setLocalStatus("Keine Segmente zum Verwerfen markiert (✕-Häkchen setzen).");
      return;
    }
    busy = true;
    updateButtons();
    setLocalStatus("Führe Retake-Auto-Schnitt aus…");
    try {
      const padMs = parseNonNegInt(padMsInp, 60, 0, 500);
      const microPunchIn = punchChk?.checked ?? true;
      const res = await hooks.fetchJson<{ dropped_count: number; kept_segments: number }>(
        "/api/transcript/cut_retakes",
        {
          method: "POST",
          body: JSON.stringify({
            asset_id: activeAssetId,
            drop_segment_ids: dropIds,
            pad_ms: padMs,
            micro_punch_in: microPunchIn,
          }),
        },
      );
      await hooks.refreshState();
      await hooks.refreshAudioMix();
      setLocalStatus(
        `Retake-Schnitt fertig ✓ (${res.dropped_count} entfernt, ${res.kept_segments} Segmente behalten).`,
      );
    } catch (err) {
      setLocalStatus(`Retake-Schnitt-Fehler: ${String(err)}`);
    } finally {
      busy = false;
      updateButtons();
    }
  }

  async function removeSilences() {
    if (!activeAssetId || busy) return;
    busy = true;
    updateButtons();
    setLocalStatus("Entferne Sprechpausen per VAD…");
    try {
      const padMs = parseNonNegInt(padMsInp, 60, 0, 500);
      const microPunchIn = punchChk?.checked ?? true;
      await hooks.fetchJson("/api/transcript/remove_silences", {
        method: "POST",
        body: JSON.stringify({
          asset_id: activeAssetId,
          pad_ms: padMs,
          micro_punch_in: microPunchIn,
        }),
      });
      await hooks.refreshState();
      await hooks.refreshAudioMix();
      setLocalStatus("Sprechpausen automatisch entfernt ✓ (Ctrl+Z rückgängig).");
    } catch (err) {
      setLocalStatus(`Stille-Schnitt-Fehler: ${String(err)}`);
    } finally {
      busy = false;
      updateButtons();
    }
  }

  assetSel?.addEventListener("change", () => {
    activeAssetId = assetSel.value;
    void loadTranscript(activeAssetId);
  });
  btnRun?.addEventListener("click", () => void runTranscribe());
  btnSave?.addEventListener("click", () => void saveEdits(true));
  btnSrt?.addEventListener("click", () => void downloadSubtitles("srt"));
  btnVtt?.addEventListener("click", () => void downloadSubtitles("vtt"));
  btnKaraoke?.addEventListener("click", () => void applyKaraoke());
  btnCutRetakes?.addEventListener("click", () => void cutRetakes());
  btnCutSilence?.addEventListener("click", () => void removeSilences());
  btnOpenAdmin?.addEventListener("click", () => hooks.openAdminModels());

  function syncAssets(assets: CaptionAssetSummary[], preferredAssetId?: string | null) {
    if (!assetSel) return;
    const playable = assets.filter((a) => a.kind === "video" || a.kind === "audio");
    const prev = activeAssetId;
    assetSel.innerHTML = "";
    if (playable.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "Kein Video-/Audio-Asset im Projekt";
      assetSel.appendChild(opt);
      activeAssetId = "";
      currentTranscript = null;
      renderTranscriptList();
      return;
    }

    for (const a of playable) {
      const opt = document.createElement("option");
      opt.value = a.id;
      const baseName = a.path.split(/[\\/]/).pop() ?? a.id;
      opt.textContent = `${a.id} · ${baseName}`;
      assetSel.appendChild(opt);
    }

    const wanted =
      (preferredAssetId && playable.some((a) => a.id === preferredAssetId) && preferredAssetId) ||
      (prev && playable.some((a) => a.id === prev) && prev) ||
      playable[0].id;

    activeAssetId = wanted;
    assetSel.value = wanted;
    updateButtons();
  }

  return {
    syncAssets,
    refreshActive: async () => {
      syncAssets(hooks.getAssets(), hooks.getSelectedAssetId());
      await loadTranscript(activeAssetId);
    },
  };
}
