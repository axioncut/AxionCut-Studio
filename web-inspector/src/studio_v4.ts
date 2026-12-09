/**
 * AetherCut Studio UI v4 Modules:
 * 1. Projekt-Manager Modal (Neu, Öffnen, Speichern unter + Admin-Broadcast-Defaults)
 * 2. Clip-Eigenschaften im Video-Inspector (BlendMode, Transition In/Out, Clip-Audio)
 * 3. Fairlight Audio-Mixer (5 Bus-Fader, Mute, Live-EBU-R128-LUFS & 1-Klick-Mastering)
 * 4. Live KI-Regie-Assistent (gekoppelt an Admin-KI-Routing + Offline-Regie-Engine)
 */

export interface V4TransitionSpec {
  kind: { kind: string; rgba?: number[]; angle_deg?: number };
  duration_ticks: number;
}

export interface V4ClipAudio {
  bus: string;
  muted: boolean;
  gain_db: unknown;
  pan?: number;
  audio_in_offset_ticks?: number;
  audio_out_offset_ticks?: number;
  fade_in_ticks: number;
  fade_out_ticks: number;
  dsp?: Record<string, unknown>;
}

export interface V4ClipLike {
  id: string;
  asset_id: string;
  blend_mode: string;
  transition_in?: V4TransitionSpec | null;
  transition_out?: V4TransitionSpec | null;
  audio?: V4ClipAudio | null;
}

export interface StudioV4Callbacks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  onProjectChanged?: () => void;
  getPlayheadTick: () => number;
  getSelectedClipId: () => string | null;
  openAdminRouting: () => void;
  setStatusHint: (msg: string) => void;
  doUndo: () => Promise<void>;
}

export interface StudioV4Controller {
  openProjectModal: () => Promise<void>;
  closeProjectModal: () => void;
  isModalOpen: () => boolean;
  quickSaveProject: () => Promise<void>;
  syncSelectedClip: (clip: V4ClipLike | null) => void;
  refreshFairlight: () => Promise<void>;
  refreshAiStatus: () => Promise<void>;
}

const TICKS_PER_MS = 7_056_000;

interface InspectedProj {
  name: string;
  path: string;
  exists: boolean;
  pinned: boolean;
  last_opened_unix: number;
  modified_unix: number;
  file_size_bytes: number;
  width: number;
  height: number;
  fps_num: number;
  fps_den: number;
  duration_sec: number;
  track_count: number;
  clip_count: number;
}

interface FsDriveEntry {
  label: string;
  path: string;
}

interface FsQuickLink {
  label: string;
  path: string;
  icon: string;
}

interface FsProjectMeta {
  name: string;
  width: number;
  height: number;
  fps_num: number;
  fps_den: number;
  duration_sec: number;
  track_count: number;
  clip_count: number;
}

interface FsDirEntry {
  name: string;
  path: string;
  is_dir: boolean;
  is_project: boolean;
  size_bytes: number;
  modified_unix: number;
  project_meta: FsProjectMeta | null;
}

interface FsListResp {
  current_dir: string;
  parent_dir: string | null;
  highlight_path: string | null;
  native_dialogs_available: boolean;
  desktop_name: string;
  drives: FsDriveEntry[];
  quick_links: FsQuickLink[];
  entries: FsDirEntry[];
}

interface RevealResp {
  ok: boolean;
  native_opened: boolean;
  desktop_isolated: boolean;
  path: string;
  parent_dir: string;
}

interface ProjectListResp {
  current_path: string | null;
  current?: {
    name: string;
    path: string | null;
    revision_id: number;
    width: number;
    height: number;
    fps_num: number;
    fps_den: number;
    duration_sec: number;
    track_count: number;
    clip_count: number;
    asset_count: number;
    exists: boolean;
  };
  recent_previous?: InspectedProj[];
  discovered?: InspectedProj[];
  projects: Array<{ name: string; path: string; current: boolean }>;
  defaults: { fps: number; target_lufs: number; output_colorspace: string };
}

interface AudioMixerResp {
  revision_id: number;
  target_lufs: number;
  integrated_lufs: number;
  true_peak_dbtp: number;
  peak_dbfs: number;
  clipped_samples: number;
  total_frames: number;
  sample_rate: number;
  audio_buses: Record<string, { gain_db: number; muted: boolean }>;
}

interface AudioMasterResp {
  applied: boolean;
  target_lufs?: number;
  delta_db: number;
  before_lufs: number;
  after_lufs: number;
  before_true_peak_dbtp: number;
  after_true_peak_dbtp: number;
  message: string;
}

interface AiStatusResp {
  primary_id: string;
  primary_label: string;
  primary_provider: string;
  primary_location: string;
  primary_model: string;
  primary_ready: boolean;
  fallback_id: string;
  fallback_label: string;
  offline_mode_only: boolean;
  active_mode_hint: string;
}

interface AiChatResp {
  reply: string;
  engine_used: string;
  provider_label: string;
  latency_ms: number;
  actions: Array<{ action: string; ok: boolean; summary: string }>;
  project_changed: boolean;
  revision_id: number;
}

function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function readGainDb(val: unknown): number {
  if (typeof val === "number") return val;
  if (val && typeof val === "object" && "keyframes" in (val as Record<string, unknown>)) {
    const kfs = (val as { keyframes: Array<{ value: number }> }).keyframes;
    if (kfs.length > 0 && typeof kfs[0].value === "number") return kfs[0].value;
  }
  return 0;
}

export function initStudioV4(cb: StudioV4Callbacks): StudioV4Controller {
  // =========================================================================
  // 1. PROJEKT-MANAGER MODAL (LETZTE 3+, NATIVER WINDOWS-DATEIDIALOG, BACKUP)
  // =========================================================================
  const modal = document.getElementById("project-modal") as HTMLElement;
  const btnOpenModal = document.getElementById("btn-project-manager") as HTMLButtonElement;
  const btnCloseModal = document.getElementById("btn-proj-modal-close") as HTMLButtonElement;
  const btnQuickSave = document.getElementById("btn-pm-quick-save") as HTMLButtonElement;
  const btnBrowseOpenTop = document.getElementById("btn-pm-browse-open") as HTMLButtonElement;
  const btnBrowseOpenInline = document.getElementById("btn-pm-open-browse-inline") as HTMLButtonElement;
  const btnNewBrowse = document.getElementById("btn-pm-new-browse") as HTMLButtonElement;
  const btnSaveBrowse = document.getElementById("btn-pm-save-browse") as HTMLButtonElement;

  const pmActiveName = document.getElementById("pm-active-name") as HTMLInputElement;
  const btnPmRename = document.getElementById("btn-pm-rename") as HTMLButtonElement;
  const pmActiveMeta = document.getElementById("pm-active-meta") as HTMLElement;
  const pmActivePath = document.getElementById("pm-active-path") as HTMLElement;
  const btnPmDuplicate = document.getElementById("btn-pm-duplicate") as HTMLButtonElement;
  const btnPmArchive = document.getElementById("btn-pm-archive") as HTMLButtonElement;
  const btnPmRevealActive = document.getElementById("btn-pm-reveal-active") as HTMLButtonElement;

  const pmSearch = document.getElementById("pm-search") as HTMLInputElement;
  const pmRecentListEl = document.getElementById("pm-recent-list") as HTMLElement;
  const projListEl = document.getElementById("pm-projects-list") as HTMLElement;
  const pmDiscoveredCount = document.getElementById("pm-discovered-count") as HTMLElement;
  const pmOpenPath = document.getElementById("pm-open-path") as HTMLInputElement;
  const btnPmOpen = document.getElementById("btn-pm-open") as HTMLButtonElement;
  const pmNewName = document.getElementById("pm-new-name") as HTMLInputElement;
  const pmNewPreset = document.getElementById("pm-new-preset") as HTMLSelectElement;
  const pmNewPath = document.getElementById("pm-new-path") as HTMLInputElement;
  const btnPmCreate = document.getElementById("btn-pm-create") as HTMLButtonElement;
  const pmSavePath = document.getElementById("pm-save-path") as HTMLInputElement;
  const btnPmSaveAs = document.getElementById("btn-pm-save-as") as HTMLButtonElement;
  const pmDefaultsNote = document.getElementById("pm-defaults-note") as HTMLElement;
  const pmStatusEl = document.getElementById("pm-status") as HTMLElement;

  let cachedListData: ProjectListResp | null = null;
  let activeProjectPath: string | null = null;

  function setPmStatus(msg: string, isErr = false) {
    pmStatusEl.textContent = msg;
    pmStatusEl.classList.toggle("err", isErr);
  }

  function formatRelTime(unixSec: number): string {
    if (!unixSec) return "--";
    const diff = Math.max(0, Math.floor(Date.now() / 1000) - unixSec);
    if (diff < 60) return "gerade eben";
    if (diff < 3600) return `vor ${Math.floor(diff / 60)} Min.`;
    if (diff < 86400) return `vor ${Math.floor(diff / 3600)} Std.`;
    const d = new Date(unixSec * 1000);
    return d.toLocaleDateString("de-DE", { day: "2-digit", month: "2-digit", year: "2-digit" });
  }

  function formatBytes(b: number): string {
    if (!b) return "--";
    if (b < 1024) return `${b} B`;
    if (b < 1024 * 1024) return `${(b / 1024).toFixed(1)} KB`;
    return `${(b / (1024 * 1024)).toFixed(1)} MB`;
  }

  function buildProjectCard(p: InspectedProj, isRecentSlot: boolean, slotRank?: number): HTMLElement {
    const fps = p.fps_den > 0 ? p.fps_num / p.fps_den : 30;
    const row = document.createElement("div");
    row.className = `pm-proj-row ${p.pinned ? "pinned" : ""} ${!p.exists ? "missing" : ""}`;
    const rankBadge =
      isRecentSlot && slotRank !== undefined && slotRank < 3
        ? `<span class="pm-rank-badge">#${slotRank + 1}</span>`
        : "";
    const missingBadge = !p.exists ? `<span class="pm-missing-badge">DATEI FEHLT</span>` : "";

    row.innerHTML = `
      <div class="pm-proj-info">
        <div class="pm-proj-name">
          ${rankBadge}
          <button class="pm-star-btn ${p.pinned ? "active" : ""}" title="${p.pinned ? "Favorit lösen" : "Als Favorit anpinnen"}">${p.pinned ? "★" : "☆"}</button>
          <span class="pm-name-txt">${escapeHtml(p.name)}</span>
          ${missingBadge}
        </div>
        <div class="pm-meta-pills">
          <span class="pm-meta-chip">${p.width}×${p.height}</span>
          <span class="pm-meta-chip">${fps.toFixed(fps % 1 === 0 ? 0 : 2)} fps</span>
          <span class="pm-meta-chip">${p.duration_sec.toFixed(1)}s</span>
          <span class="pm-meta-chip">${p.track_count} Sp. · ${p.clip_count} Clips</span>
          <span class="pm-meta-chip">${formatRelTime(p.last_opened_unix || p.modified_unix)}</span>
          ${p.exists ? `<span class="pm-meta-chip">${formatBytes(p.file_size_bytes)}</span>` : ""}
        </div>
        <div class="pm-proj-path mono" title="${escapeHtml(p.path)}">${escapeHtml(p.path)}</div>
      </div>
      <div class="pm-row-actions">
        <button class="studio-btn accent pm-act-open" ${!p.exists ? "disabled" : ""}>Öffnen</button>
        <div class="pm-row-sub-acts">
          <button class="mini-btn pm-act-reveal" title="Im Windows Explorer anzeigen">📁</button>
          ${isRecentSlot ? `<button class="mini-btn pm-act-rm" title="Aus Zuletzt-geöffnet-Liste entfernen">×</button>` : ""}
          ${p.exists ? `<button class="mini-btn danger-mini pm-act-del" title="Projektdatei von Festplatte löschen">🗑</button>` : ""}
        </div>
      </div>
    `;

    row.querySelector<HTMLButtonElement>(".pm-star-btn")!.addEventListener("click", async (e) => {
      e.stopPropagation();
      try {
        await cb.fetchJson("/api/project/pin", {
          method: "POST",
          body: JSON.stringify({ path: p.path, pinned: !p.pinned }),
        });
        await loadProjectList();
      } catch (err) {
        setPmStatus(`Pin fehlgeschlagen: ${String(err)}`, true);
      }
    });

    row.querySelector<HTMLButtonElement>(".pm-act-open")!.addEventListener("click", () => {
      void openProjectByPath(p.path);
    });

    row.querySelector<HTMLButtonElement>(".pm-act-reveal")!.addEventListener("click", async () => {
      await revealProjectPath(p.path);
    });

    row.querySelector<HTMLButtonElement>(".pm-act-rm")?.addEventListener("click", async () => {
      try {
        await cb.fetchJson("/api/project/remove_recent", {
          method: "POST",
          body: JSON.stringify({ path: p.path }),
        });
        setPmStatus(`„${p.name}“ aus dem Verlauf entfernt.`);
        await loadProjectList();
      } catch (err) {
        setPmStatus(`Entfernen fehlgeschlagen: ${String(err)}`, true);
      }
    });

    row.querySelector<HTMLButtonElement>(".pm-act-del")?.addEventListener("click", async () => {
      const ok = window.confirm(
        `Projektdatei dauerhaft von der Festplatte löschen?\n\n${p.name}\n${p.path}\n\n(Medien-/Videodateien bleiben unberührt.)`,
      );
      if (!ok) return;
      try {
        await cb.fetchJson("/api/project/delete_file", {
          method: "POST",
          body: JSON.stringify({ path: p.path }),
        });
        setPmStatus(`Projektdatei „${p.name}“ gelöscht.`);
        await loadProjectList();
      } catch (err) {
        setPmStatus(`Löschen fehlgeschlagen: ${String(err)}`, true);
      }
    });

    return row;
  }

  function renderProjectLists() {
    if (!cachedListData) return;
    const q = pmSearch.value.trim().toLowerCase();
    const matches = (p: InspectedProj) =>
      !q || p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q);

    // 1. Recent previous projects (highlights last 3 + any further recent/pinned)
    const recent = (cachedListData.recent_previous ?? []).filter(matches);
    pmRecentListEl.innerHTML = "";
    if (recent.length === 0) {
      pmRecentListEl.innerHTML = `<div class="empty-hint">${
        q
          ? "Keine passenden Projekte im Verlauf."
          : "Noch keine vorherigen Projekte im Verlauf. Öffne oder erstelle Projekte — die letzten 3+ erscheinen automatisch hier."
      }</div>`;
    } else {
      recent.forEach((p, idx) => {
        pmRecentListEl.appendChild(buildProjectCard(p, true, idx));
      });
    }

    // 2. Discovered projects on disk
    const disc = (cachedListData.discovered ?? []).filter(matches);
    pmDiscoveredCount.textContent = String(disc.length);
    projListEl.innerHTML = "";
    if (disc.length === 0) {
      projListEl.innerHTML = `<div class="empty-hint">${
        q ? "Keine weiteren Treffer." : "Keine weiteren lokalen Projektdateien in projects/ oder demo_output/ gefunden."
      }</div>`;
    } else {
      disc.forEach((p) => {
        projListEl.appendChild(buildProjectCard(p, false));
      });
    }
  }

  async function loadProjectList() {
    try {
      const data = await cb.fetchJson<ProjectListResp>("/api/project/list");
      cachedListData = data;
      activeProjectPath = data.current_path;
      pmDefaultsNote.textContent = `Admin-Defaults: ${data.defaults.fps} fps · ${data.defaults.target_lufs.toFixed(1)} LUFS · ${data.defaults.output_colorspace.toUpperCase()}`;

      if (data.current) {
        const cur = data.current;
        const fps = cur.fps_den > 0 ? cur.fps_num / cur.fps_den : 30;
        pmActiveName.value = cur.name;
        pmActivePath.textContent = cur.path ?? "Noch nicht auf Festplatte gespeichert";
        pmActiveMeta.innerHTML = `
          <span class="pm-meta-chip">${cur.width}×${cur.height}</span>
          <span class="pm-meta-chip">${fps.toFixed(fps % 1 === 0 ? 0 : 2)} fps</span>
          <span class="pm-meta-chip">${cur.duration_sec.toFixed(1)}s</span>
          <span class="pm-meta-chip">${cur.track_count} Spuren · ${cur.clip_count} Clips</span>
          <span class="pm-meta-chip">${cur.asset_count} Assets</span>
          <span class="pm-meta-chip">REV ${cur.revision_id}</span>
        `;
        btnPmRevealActive.disabled = !cur.path;
      }

      if (data.current_path) {
        pmSavePath.value = data.current_path;
      }
      renderProjectLists();
    } catch (err) {
      setPmStatus(`Projektliste konnte nicht geladen werden: ${String(err)}`, true);
    }
  }

  async function openProjectByPath(path: string) {
    if (!path.trim()) return;
    setPmStatus("Öffne & indiziere Projekt…");
    try {
      const res = await cb.fetchJson<{ name: string }>("/api/project/open", {
        method: "POST",
        body: JSON.stringify({ path: path.trim() }),
      });
      setPmStatus(`Projekt „${res.name}“ geladen.`);
      closeProjectModal();
      cb.onProjectChanged?.();
      await cb.refreshState();
      await refreshFairlight();
      cb.setStatusHint(`Projekt geöffnet: ${res.name}`);
    } catch (err) {
      setPmStatus(`Öffnen fehlgeschlagen: ${String(err)}`, true);
    }
  }

  // =========================================================================
  // 1B. STUDIO FILE EXPLORER MODAL (LOKALER DATEI-EXPLORER DIREKT IN FIREFOX)
  // =========================================================================
  const fsModal = document.getElementById("fs-explorer-modal") as HTMLElement;
  const fsTitle = document.getElementById("fs-title") as HTMLElement;
  const fsSubtitle = document.getElementById("fs-subtitle") as HTMLElement;
  const btnFsNativeWin = document.getElementById("btn-fs-native-win") as HTMLButtonElement;
  const fsModePill = document.getElementById("fs-mode-pill") as HTMLElement;
  const btnFsClose = document.getElementById("btn-fs-close") as HTMLButtonElement;
  const btnFsUp = document.getElementById("btn-fs-up") as HTMLButtonElement;
  const fsPathInput = document.getElementById("fs-path-input") as HTMLInputElement;
  const btnFsGo = document.getElementById("btn-fs-go") as HTMLButtonElement;
  const btnFsMkdirToggle = document.getElementById("btn-fs-mkdir-toggle") as HTMLButtonElement;
  const btnFsRefresh = document.getElementById("btn-fs-refresh") as HTMLButtonElement;
  const fsMkdirBar = document.getElementById("fs-mkdir-bar") as HTMLElement;
  const fsMkdirName = document.getElementById("fs-mkdir-name") as HTMLInputElement;
  const btnFsMkdirConfirm = document.getElementById("btn-fs-mkdir-confirm") as HTMLButtonElement;
  const btnFsMkdirCancel = document.getElementById("btn-fs-mkdir-cancel") as HTMLButtonElement;
  const fsQuickLinksEl = document.getElementById("fs-quick-links") as HTMLElement;
  const fsDrivesListEl = document.getElementById("fs-drives-list") as HTMLElement;
  const fsFilterInput = document.getElementById("fs-filter-input") as HTMLInputElement;
  const chkFsShowAll = document.getElementById("chk-fs-show-all") as HTMLInputElement;
  const fsEntryCount = document.getElementById("fs-entry-count") as HTMLElement;
  const fsEntriesList = document.getElementById("fs-entries-list") as HTMLElement;
  const fsSaveRow = document.getElementById("fs-save-row") as HTMLElement;
  const fsFilenameInput = document.getElementById("fs-filename-input") as HTMLInputElement;
  const fsStatus = document.getElementById("fs-status") as HTMLElement;
  const btnFsCopyPath = document.getElementById("btn-fs-copy-path") as HTMLButtonElement;
  const btnFsCancel = document.getElementById("btn-fs-cancel") as HTMLButtonElement;
  const btnFsConfirm = document.getElementById("btn-fs-confirm") as HTMLButtonElement;

  type FsMode = "open" | "save" | "reveal";
  let fsMode: FsMode = "open";
  let fsAutoOpen = true;
  let fsTargetInput: HTMLInputElement | null = null;
  let fsDefaultName: string | undefined;
  let fsData: FsListResp | null = null;
  let fsSelectedPath: string | null = null;
  let fsSelectedIsDir = false;

  function setFsStatus(msg: string, isErr = false) {
    fsStatus.textContent = msg;
    fsStatus.classList.toggle("err", isErr);
  }

  function joinWinPath(dir: string, file: string): string {
    const cleanDir = dir.replace(/[\\/]+$/, "");
    const sep = cleanDir.includes("\\") ? "\\" : "/";
    return `${cleanDir}${sep}${file}`;
  }

  function updateFsConfirmState() {
    if (fsMode === "save") {
      const fn = fsFilenameInput.value.trim();
      btnFsConfirm.disabled = !fn || !fsData;
      btnFsConfirm.textContent = "Speicherort übernehmen";
      if (fn && fsData) {
        setFsStatus(joinWinPath(fsData.current_dir, fn));
      }
    } else if (fsMode === "open") {
      btnFsConfirm.disabled = !fsSelectedPath || fsSelectedIsDir;
      btnFsConfirm.textContent = fsAutoOpen ? "Projekt öffnen" : "Datei auswählen";
      if (fsSelectedPath) {
        setFsStatus(fsSelectedPath);
      }
    } else {
      btnFsConfirm.disabled = !fsSelectedPath || fsSelectedIsDir;
      btnFsConfirm.textContent = "Projekt öffnen";
      btnFsCopyPath.classList.toggle("hidden", !fsSelectedPath && !fsData?.current_dir);
    }
  }

  function renderFsEntries() {
    if (!fsData) return;
    const q = fsFilterInput.value.trim().toLowerCase();
    const filtered = fsData.entries.filter((ent) => {
      if (!q) return true;
      return (
        ent.name.toLowerCase().includes(q) ||
        (ent.project_meta?.name.toLowerCase().includes(q) ?? false)
      );
    });
    fsEntryCount.textContent = `${filtered.length} ${filtered.length === 1 ? "Eintrag" : "Einträge"}`;
    fsEntriesList.innerHTML = "";

    if (filtered.length === 0) {
      fsEntriesList.innerHTML = `<div class="empty-hint">${
        q
          ? "Keine passenden Dateien oder Ordner in diesem Verzeichnis."
          : chkFsShowAll.checked
            ? "Dieser Ordner ist leer."
            : "Keine Unterordner oder .json-Projektdateien in diesem Ordner. Aktiviere „Alle Dateien“, um alle Dateitypen zu sehen."
      }</div>`;
      return;
    }

    for (const ent of filtered) {
      const row = document.createElement("div");
      const isSelected =
        fsSelectedPath !== null && ent.path.toLowerCase() === fsSelectedPath.toLowerCase();
      row.className = `fs-row ${ent.is_dir ? "is-dir" : "is-file"} ${ent.is_project ? "is-project" : ""} ${
        isSelected ? "selected" : ""
      }`;
      const icon = ent.is_dir ? "📁" : ent.is_project ? "🎬" : "📄";
      let metaHtml = "";
      if (ent.project_meta) {
        const pm = ent.project_meta;
        const fps = pm.fps_den > 0 ? pm.fps_num / pm.fps_den : 30;
        metaHtml = `
          <div class="fs-row-sub">
            <span class="fs-proj-badge">AETHERCUT</span>
            <span class="pm-meta-chip">${escapeHtml(pm.name)}</span>
            <span class="pm-meta-chip">${pm.width}×${pm.height} · ${fps.toFixed(fps % 1 === 0 ? 0 : 2)} fps</span>
            <span class="pm-meta-chip">${pm.clip_count} Clips · ${pm.duration_sec.toFixed(1)}s</span>
          </div>
        `;
      }

      row.innerHTML = `
        <div class="fs-row-left">
          <span class="fs-row-icon">${icon}</span>
          <div class="fs-row-text">
            <span class="fs-row-name" title="${escapeHtml(ent.path)}">${escapeHtml(ent.name)}</span>
            ${metaHtml}
          </div>
        </div>
        <div class="fs-row-right">
          <span>${ent.is_dir ? "Ordner" : formatBytes(ent.size_bytes)}</span>
          <span>${formatRelTime(ent.modified_unix)}</span>
        </div>
      `;

      row.addEventListener("click", () => {
        fsSelectedPath = ent.path;
        fsSelectedIsDir = ent.is_dir;
        if (!ent.is_dir && fsMode === "save") {
          fsFilenameInput.value = ent.name;
        }
        renderFsEntries();
        updateFsConfirmState();
      });

      row.addEventListener("dblclick", () => {
        if (ent.is_dir) {
          void loadFsDirectory(ent.path);
        } else {
          fsSelectedPath = ent.path;
          fsSelectedIsDir = false;
          if (fsMode === "save") {
            fsFilenameInput.value = ent.name;
          }
          void confirmFsSelection();
        }
      });

      fsEntriesList.appendChild(row);
    }
  }

  function renderFsSidebar() {
    if (!fsData) return;
    const curLower = fsData.current_dir.toLowerCase();

    fsQuickLinksEl.innerHTML = "";
    for (const ql of fsData.quick_links) {
      const btn = document.createElement("button");
      btn.className = `fs-side-btn ${ql.path.toLowerCase() === curLower ? "active" : ""}`;
      btn.title = ql.path;
      btn.innerHTML = `<span>${ql.icon}</span><span>${escapeHtml(ql.label)}</span>`;
      btn.addEventListener("click", () => void loadFsDirectory(ql.path));
      fsQuickLinksEl.appendChild(btn);
    }

    fsDrivesListEl.innerHTML = "";
    for (const drv of fsData.drives) {
      const btn = document.createElement("button");
      const active = curLower.startsWith(drv.path.toLowerCase());
      btn.className = `fs-side-btn ${active ? "active" : ""}`;
      btn.title = drv.path;
      btn.innerHTML = `<span>💾</span><span>${escapeHtml(drv.label)}</span>`;
      btn.addEventListener("click", () => void loadFsDirectory(drv.path));
      fsDrivesListEl.appendChild(btn);
    }
  }

  async function loadFsDirectory(targetPath?: string) {
    setFsStatus("Lade Ordner…");
    try {
      const params = new URLSearchParams();
      if (targetPath?.trim()) params.set("path", targetPath.trim());
      params.set("filter", chkFsShowAll.checked ? "all" : "projects");
      const data = await cb.fetchJson<FsListResp>(`/api/fs/list?${params.toString()}`);
      fsData = data;
      fsPathInput.value = data.current_dir;
      btnFsUp.disabled = !data.parent_dir;

      btnFsNativeWin.classList.toggle("hidden", !data.native_dialogs_available || fsMode === "reveal");
      fsModePill.textContent = data.native_dialogs_available
        ? "Studio-Explorer"
        : "Studio-Explorer (Direkt)";
      fsModePill.title = data.native_dialogs_available
        ? "Läuft im Browser; optional ist oben auch der native Windows-Dialog verfügbar."
        : `Server läuft auf Hintergrund-Desktop (${data.desktop_name}) — der integrierte Studio Datei-Explorer greift direkt auf alle Laufwerke zu.`;

      if (data.highlight_path) {
        fsSelectedPath = data.highlight_path;
        fsSelectedIsDir = false;
      } else {
        fsSelectedPath = null;
        fsSelectedIsDir = false;
      }

      renderFsSidebar();
      renderFsEntries();
      setFsStatus(data.highlight_path ?? data.current_dir);
      updateFsConfirmState();
    } catch (err) {
      setFsStatus(`Ordner-Fehler: ${String(err)}`, true);
    }
  }

  function closeFileExplorer() {
    fsModal.classList.add("hidden");
    fsMkdirBar.classList.add("hidden");
  }

  async function openFileExplorer(opts: {
    mode: FsMode;
    initialPath?: string;
    defaultFileName?: string;
    autoOpen?: boolean;
    targetInput?: HTMLInputElement | null;
  }) {
    fsMode = opts.mode;
    fsAutoOpen = opts.autoOpen ?? true;
    fsTargetInput = opts.targetInput ?? null;
    fsDefaultName = opts.defaultFileName;
    fsSelectedPath = null;
    fsSelectedIsDir = false;
    fsFilterInput.value = "";
    fsMkdirBar.classList.add("hidden");

    if (fsMode === "open") {
      fsTitle.textContent = "Datei-Explorer — Projektdatei öffnen";
      fsSubtitle.textContent = "Doppelklick auf einen Ordner zum Navigieren · Doppelklick auf eine Projektdatei zum Öffnen";
      fsSaveRow.classList.add("hidden");
      btnFsCopyPath.classList.add("hidden");
      chkFsShowAll.checked = false;
    } else if (fsMode === "save") {
      fsTitle.textContent = "Datei-Explorer — Speicherort wählen";
      fsSubtitle.textContent = "Zielordner wählen (oder neuen Ordner erstellen) und Dateinamen bestätigen";
      fsSaveRow.classList.remove("hidden");
      btnFsCopyPath.classList.add("hidden");
      chkFsShowAll.checked = false;
      fsFilenameInput.value = opts.defaultFileName?.trim() || "projekt.aethercut.json";
    } else {
      fsTitle.textContent = "Datei-Explorer — Projektordner";
      fsSubtitle.textContent = "Direkte Ordneransicht im Studio · Pfad kopieren oder Projekt direkt öffnen";
      fsSaveRow.classList.add("hidden");
      btnFsCopyPath.classList.remove("hidden");
      chkFsShowAll.checked = true;
    }

    fsModal.classList.remove("hidden");
    await loadFsDirectory(opts.initialPath);
    if (fsMode === "save") {
      fsFilenameInput.focus();
      fsFilenameInput.select();
    }
  }

  async function confirmFsSelection() {
    if (!fsData) return;
    if (fsMode === "save") {
      let fn = fsFilenameInput.value.trim();
      if (!fn) {
        setFsStatus("Bitte einen Dateinamen eingeben.", true);
        return;
      }
      if (!fn.toLowerCase().endsWith(".json")) {
        fn = `${fn}.aethercut.json`;
      }
      const fullPath = joinWinPath(fsData.current_dir, fn);
      if (fsTargetInput) {
        fsTargetInput.value = fullPath;
      }
      closeFileExplorer();
      setPmStatus(`Zielpfad gewählt: ${fullPath}`);
      return;
    }

    if (!fsSelectedPath || fsSelectedIsDir) return;
    const chosen = fsSelectedPath;
    closeFileExplorer();
    pmOpenPath.value = chosen;
    if (fsAutoOpen || fsMode === "reveal") {
      await openProjectByPath(chosen);
    } else {
      setPmStatus(`Ausgewählt: ${chosen}`);
    }
  }

  async function browseOpenNative(autoOpen: boolean) {
    const startPath = pmOpenPath.value.trim() || activeProjectPath || undefined;
    await openFileExplorer({ mode: "open", initialPath: startPath, autoOpen });
  }

  async function browseSaveNative(targetInput: HTMLInputElement, defaultName?: string) {
    const currentVal = targetInput.value.trim();
    const initialPath = currentVal || activeProjectPath || undefined;
    await openFileExplorer({
      mode: "save",
      initialPath,
      defaultFileName: defaultName,
      targetInput,
    });
  }

  async function revealProjectPath(path: string) {
    try {
      const res = await cb.fetchJson<RevealResp>("/api/project/reveal", {
        method: "POST",
        body: JSON.stringify({ path }),
      });
      if (res.native_opened) {
        setPmStatus(`Im Windows Explorer geöffnet: ${res.path}`);
      } else {
        setPmStatus(`Studio Datei-Explorer geöffnet: ${res.parent_dir}`);
        await openFileExplorer({ mode: "reveal", initialPath: res.path, autoOpen: true });
      }
    } catch (err) {
      setPmStatus(`Explorer-Fehler: ${String(err)}`, true);
    }
  }

  // Optional native Windows dialog trigger inside Studio File Explorer (only visible on interactive desktop)
  btnFsNativeWin.addEventListener("click", async () => {
    setFsStatus("Nativer Windows-Dateidialog wird geöffnet…");
    try {
      if (fsMode === "save") {
        const res = await cb.fetchJson<{ cancelled: boolean; path: string | null }>("/api/project/browse_save", {
          method: "POST",
          body: JSON.stringify({ default_name: fsFilenameInput.value.trim() || fsDefaultName }),
        });
        if (res.cancelled || !res.path) {
          setFsStatus("Windows-Speicherdialog abgebrochen.");
          return;
        }
        if (fsTargetInput) fsTargetInput.value = res.path;
        closeFileExplorer();
        setPmStatus(`Zielpfad gewählt: ${res.path}`);
      } else {
        const res = await cb.fetchJson<{
          cancelled: boolean;
          path: string | null;
          opened?: boolean;
          name?: string;
        }>("/api/project/browse_open", {
          method: "POST",
          body: JSON.stringify({ auto_open: fsAutoOpen }),
        });
        if (res.cancelled || !res.path) {
          setFsStatus("Windows-Dateidialog abgebrochen.");
          return;
        }
        closeFileExplorer();
        pmOpenPath.value = res.path;
        if (res.opened) {
          closeProjectModal();
          await cb.refreshState();
          await refreshFairlight();
          cb.setStatusHint(`Projekt geöffnet: ${res.name ?? res.path}`);
        } else {
          await openProjectByPath(res.path);
        }
      }
    } catch (err) {
      setFsStatus(`Windows-Dialog nicht verfügbar: ${String(err)}`, true);
    }
  });

  btnFsClose.addEventListener("click", () => closeFileExplorer());
  btnFsCancel.addEventListener("click", () => closeFileExplorer());
  fsModal.addEventListener("click", (e) => {
    if (e.target === fsModal) closeFileExplorer();
  });
  btnFsUp.addEventListener("click", () => {
    if (fsData?.parent_dir) void loadFsDirectory(fsData.parent_dir);
  });
  btnFsGo.addEventListener("click", () => void loadFsDirectory(fsPathInput.value));
  fsPathInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void loadFsDirectory(fsPathInput.value);
    }
  });
  btnFsRefresh.addEventListener("click", () => void loadFsDirectory(fsData?.current_dir ?? fsPathInput.value));
  fsFilterInput.addEventListener("input", () => renderFsEntries());
  chkFsShowAll.addEventListener("change", () => void loadFsDirectory(fsData?.current_dir ?? fsPathInput.value));
  fsFilenameInput.addEventListener("input", () => updateFsConfirmState());
  fsFilenameInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void confirmFsSelection();
    }
  });
  btnFsConfirm.addEventListener("click", () => void confirmFsSelection());

  btnFsCopyPath.addEventListener("click", async () => {
    const p = fsSelectedPath ?? fsData?.current_dir;
    if (!p) return;
    try {
      await navigator.clipboard.writeText(p);
      setFsStatus(`Pfad kopiert: ${p}`);
    } catch {
      setFsStatus(p);
    }
  });

  btnFsMkdirToggle.addEventListener("click", () => {
    fsMkdirBar.classList.toggle("hidden");
    if (!fsMkdirBar.classList.contains("hidden")) {
      fsMkdirName.value = "";
      fsMkdirName.focus();
    }
  });
  btnFsMkdirCancel.addEventListener("click", () => fsMkdirBar.classList.add("hidden"));
  const doCreateFolder = async () => {
    if (!fsData) return;
    const name = fsMkdirName.value.trim();
    if (!name) return;
    try {
      const res = await cb.fetchJson<{ ok: boolean; path: string }>("/api/fs/mkdir", {
        method: "POST",
        body: JSON.stringify({ parent: fsData.current_dir, name }),
      });
      fsMkdirBar.classList.add("hidden");
      await loadFsDirectory(res.path);
      setFsStatus(`Ordner erstellt: ${res.path}`);
    } catch (err) {
      setFsStatus(`Ordner erstellen fehlgeschlagen: ${String(err)}`, true);
    }
  };
  btnFsMkdirConfirm.addEventListener("click", () => void doCreateFolder());
  fsMkdirName.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void doCreateFolder();
    }
  });

  async function quickSaveProject() {
    setPmStatus("Speichere Projekt atomar…");
    try {
      const res = await cb.fetchJson<{ saved_path: string; name: string }>("/api/project/save", {
        method: "POST",
        body: JSON.stringify({}),
      });
      setPmStatus(`Gespeichert: ${res.saved_path}`);
      cb.setStatusHint(`Projekt gespeichert: ${res.name}`);
      if (!modal.classList.contains("hidden")) {
        await loadProjectList();
      }
    } catch (err) {
      setPmStatus(`Speichern fehlgeschlagen: ${String(err)}`, true);
      cb.setStatusHint(`Speichern fehlgeschlagen: ${String(err)}`);
    }
  }

  async function openProjectModal() {
    modal.classList.remove("hidden");
    setPmStatus("Bereit");
    await loadProjectList();
  }

  function closeProjectModal() {
    modal.classList.add("hidden");
  }

  btnOpenModal.addEventListener("click", () => void openProjectModal());
  btnCloseModal.addEventListener("click", () => closeProjectModal());
  modal.addEventListener("click", (e) => {
    if (e.target === modal) closeProjectModal();
  });
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      if (!fsModal.classList.contains("hidden")) {
        closeFileExplorer();
      } else if (!modal.classList.contains("hidden")) {
        closeProjectModal();
      }
    }
  });

  pmSearch.addEventListener("input", renderProjectLists);
  btnQuickSave.addEventListener("click", () => void quickSaveProject());
  btnBrowseOpenTop.addEventListener("click", () => void browseOpenNative(true));
  btnBrowseOpenInline.addEventListener("click", () => void browseOpenNative(true));

  // If the user clicks "Öffnen" with an empty path input, open the native Windows file manager automatically!
  btnPmOpen.addEventListener("click", () => {
    if (!pmOpenPath.value.trim()) {
      void browseOpenNative(true);
    } else {
      void openProjectByPath(pmOpenPath.value);
    }
  });

  btnNewBrowse.addEventListener("click", () => {
    const safe = (pmNewName.value.trim() || "projekt").toLowerCase().replace(/[^a-z0-9]+/g, "_");
    void browseSaveNative(pmNewPath, `${safe}.aethercut.json`);
  });

  btnSaveBrowse.addEventListener("click", () => {
    const safe = (pmActiveName.value.trim() || "projekt").toLowerCase().replace(/[^a-z0-9]+/g, "_");
    void browseSaveNative(pmSavePath, `${safe}.aethercut.json`);
  });

  btnPmRename.addEventListener("click", async () => {
    const nextName = pmActiveName.value.trim();
    if (!nextName) return;
    setPmStatus("Benenne Projekt um…");
    try {
      await cb.fetchJson("/api/project/rename", {
        method: "POST",
        body: JSON.stringify({ name: nextName }),
      });
      await cb.refreshState();
      await loadProjectList();
      setPmStatus(`Projekt umbenannt in „${nextName}“.`);
      cb.setStatusHint(`Projekt umbenannt: ${nextName}`);
    } catch (err) {
      setPmStatus(`Umbenennen fehlgeschlagen: ${String(err)}`, true);
    }
  });

  btnPmDuplicate.addEventListener("click", async () => {
    setPmStatus("Erstelle Projekt-Kopie…");
    try {
      const res = await cb.fetchJson<{ name: string; path: string }>("/api/project/duplicate", {
        method: "POST",
        body: JSON.stringify({}),
      });
      setPmStatus(`Kopie erstellt: ${res.name} (${res.path})`);
      await loadProjectList();
      cb.setStatusHint(`Projekt dupliziert: ${res.name}`);
    } catch (err) {
      setPmStatus(`Duplizieren fehlgeschlagen: ${String(err)}`, true);
    }
  });

  btnPmArchive.addEventListener("click", async () => {
    setPmStatus("Erzeuge portables Backup-Archiv inkl. Assets & Lockfile…");
    try {
      const res = await cb.fetchJson<{ archive_dir: string; asset_count: number }>("/api/project/archive", {
        method: "POST",
        body: JSON.stringify({}),
      });
      setPmStatus(`Backup-Archiv erstellt (${res.asset_count} Assets): ${res.archive_dir}`);
      cb.setStatusHint(`Projekt-Backup gesichert: ${res.archive_dir}`);
    } catch (err) {
      setPmStatus(`Backup fehlgeschlagen: ${String(err)}`, true);
    }
  });

  btnPmRevealActive.addEventListener("click", async () => {
    if (!activeProjectPath) return;
    await revealProjectPath(activeProjectPath);
  });

  btnPmCreate.addEventListener("click", async () => {
    const name = pmNewName.value.trim() || "Neues Studio-Projekt";
    const [w, h, fps] = pmNewPreset.value.split("x").map(Number);
    setPmStatus("Erstelle Projekt…");
    try {
      await cb.fetchJson("/api/project/new", {
        method: "POST",
        body: JSON.stringify({
          name,
          width: w || 1920,
          height: h || 1080,
          fps_num: fps || 30,
          fps_den: 1,
          save_path: pmNewPath.value.trim() || null,
        }),
      });
      closeProjectModal();
      cb.onProjectChanged?.();
      await cb.refreshState();
      await refreshFairlight();
      cb.setStatusHint(`Neues Projekt „${name}“ erstellt (${w}×${h} @ ${fps} fps)`);
    } catch (err) {
      setPmStatus(`Erstellen fehlgeschlagen: ${String(err)}`, true);
    }
  });

  btnPmSaveAs.addEventListener("click", async () => {
    const path = pmSavePath.value.trim();
    if (!path) {
      void browseSaveNative(pmSavePath);
      return;
    }
    setPmStatus("Speichere atomar…");
    try {
      const res = await cb.fetchJson<{ saved_path: string }>("/api/project/save_as", {
        method: "POST",
        body: JSON.stringify({ path }),
      });
      setPmStatus(`Gespeichert unter: ${res.saved_path}`);
      await loadProjectList();
      cb.setStatusHint(`Projekt gespeichert: ${res.saved_path}`);
    } catch (err) {
      setPmStatus(`Speichern fehlgeschlagen: ${String(err)}`, true);
    }
  });

  // =========================================================================
  // 2. CLIP BLENDMODE, TRANSITIONS & AUDIO EDITOR (VIDEO INSPECTOR)
  // =========================================================================
  const selBlend = document.getElementById("in-blend-mode") as HTMLSelectElement;
  const selTrIn = document.getElementById("in-tr-in-kind") as HTMLSelectElement;
  const inTrInMs = document.getElementById("in-tr-in-ms") as HTMLInputElement;
  const selTrOut = document.getElementById("in-tr-out-kind") as HTMLSelectElement;
  const inTrOutMs = document.getElementById("in-tr-out-ms") as HTMLInputElement;
  const selClipBus = document.getElementById("in-clip-bus") as HTMLSelectElement;
  const inClipGain = document.getElementById("in-clip-gain") as HTMLInputElement;
  const inClipFadeIn = document.getElementById("in-clip-fade-in") as HTMLInputElement;
  const inClipFadeOut = document.getElementById("in-clip-fade-out") as HTMLInputElement;
  const chkClipMute = document.getElementById("in-clip-mute") as HTMLInputElement;

  let activeClipId: string | null = null;
  let syncingClip = false;

  const clipInputs: Array<HTMLInputElement | HTMLSelectElement> = [
    selBlend,
    selTrIn,
    inTrInMs,
    selTrOut,
    inTrOutMs,
    selClipBus,
    inClipGain,
    inClipFadeIn,
    inClipFadeOut,
    chkClipMute,
  ];

  function syncSelectedClip(clip: V4ClipLike | null) {
    syncingClip = true;
    activeClipId = clip ? clip.id : null;
    clipInputs.forEach((el) => {
      el.disabled = !clip;
    });
    if (!clip) {
      syncingClip = false;
      return;
    }
    selBlend.value = (clip.blend_mode || "normal").toLowerCase();

    const trIn = clip.transition_in;
    selTrIn.value = trIn ? trIn.kind.kind : "none";
    inTrInMs.value = trIn ? String(Math.round(trIn.duration_ticks / TICKS_PER_MS)) : "0";

    const trOut = clip.transition_out;
    selTrOut.value = trOut ? trOut.kind.kind : "none";
    inTrOutMs.value = trOut ? String(Math.round(trOut.duration_ticks / TICKS_PER_MS)) : "0";

    const aud = clip.audio;
    selClipBus.value = aud?.bus ?? "voice";
    inClipGain.value = readGainDb(aud?.gain_db).toFixed(1);
    inClipFadeIn.value = String(Math.round((aud?.fade_in_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS));
    inClipFadeOut.value = String(Math.round((aud?.fade_out_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS));
    chkClipMute.checked = Boolean(aud?.muted);
    syncingClip = false;
  }

  async function commitClipProperties(includeAudio: boolean) {
    if (syncingClip || !activeClipId) return;
    // If user picked a transition type while duration was 0, default to 1000ms
    if (selTrIn.value !== "none" && Number(inTrInMs.value) <= 0) inTrInMs.value = "1000";
    if (selTrOut.value !== "none" && Number(inTrOutMs.value) <= 0) inTrOutMs.value = "1000";

    const payload: Record<string, unknown> = {
      clip_id: activeClipId,
      blend_mode: selBlend.value,
      transition_in: { kind: selTrIn.value, duration_ms: Math.max(0, Number(inTrInMs.value) || 0) },
      transition_out: { kind: selTrOut.value, duration_ms: Math.max(0, Number(inTrOutMs.value) || 0) },
    };
    if (includeAudio) {
      payload.audio = {
        bus: selClipBus.value,
        gain_db: Number(inClipGain.value) || 0,
        muted: chkClipMute.checked,
        fade_in_ms: Math.max(0, Number(inClipFadeIn.value) || 0),
        fade_out_ms: Math.max(0, Number(inClipFadeOut.value) || 0),
      };
    }
    try {
      await cb.fetchJson("/api/clip/properties", {
        method: "POST",
        body: JSON.stringify(payload),
      });
      await cb.refreshState();
      if (includeAudio) {
        await cb.refreshAudioMix();
      }
      cb.setStatusHint(`Clip ${activeClipId} aktualisiert (Blend/Übergang/Audio)`);
    } catch (err) {
      cb.setStatusHint(`Clip-Update fehlgeschlagen: ${String(err)}`);
    }
  }

  for (const el of [selBlend, selTrIn, inTrInMs, selTrOut, inTrOutMs]) {
    el.addEventListener("change", () => void commitClipProperties(false));
  }
  for (const el of [selClipBus, inClipGain, inClipFadeIn, inClipFadeOut, chkClipMute]) {
    el.addEventListener("change", () => void commitClipProperties(true));
  }

  // =========================================================================
  // 3. FAIRLIGHT AUDIO-MIXER & EBU R128 BROADCAST MASTERING
  // =========================================================================
  const flLufsEl = document.getElementById("fl-lufs-val") as HTMLElement;
  const flTpEl = document.getElementById("fl-tp-val") as HTMLElement;
  const flTargetEl = document.getElementById("fl-target-val") as HTMLElement;
  const flClipEl = document.getElementById("fl-clip-val") as HTMLElement;
  const flLufsBar = document.getElementById("fl-lufs-bar") as HTMLElement;
  const flStatusEl = document.getElementById("fl-master-status") as HTMLElement;
  const flBusRack = document.getElementById("fl-bus-rack") as HTMLElement;
  const btnFlMeasure = document.getElementById("btn-fl-measure") as HTMLButtonElement;
  const btnFlMaster = document.getElementById("btn-fl-master") as HTMLButtonElement;

  const BUS_DEFS: Array<{ id: string; label: string; color: string }> = [
    { id: "voice", label: "VOICE", color: "#3b82f6" },
    { id: "screencast", label: "SCREEN", color: "#06b6d4" },
    { id: "music", label: "MUSIC", color: "#a855f7" },
    { id: "sfx", label: "SFX", color: "#f59e0b" },
    { id: "ambience", label: "ATMO", color: "#22c55e" },
  ];

  async function refreshFairlight() {
    try {
      const data = await cb.fetchJson<AudioMixerResp>("/api/audio/mixer");
      const lufsStr = data.integrated_lufs <= -65 ? "-∞ LUFS" : `${data.integrated_lufs.toFixed(1)} LUFS`;
      const tpStr = data.true_peak_dbtp <= -65 ? "-∞ dBTP" : `${data.true_peak_dbtp.toFixed(1)} dBTP`;
      flLufsEl.textContent = lufsStr;
      flTpEl.textContent = tpStr;
      flTargetEl.textContent = `${data.target_lufs.toFixed(1)} LUFS`;
      flClipEl.textContent = String(data.clipped_samples);

      const lufsDiff = Math.abs(data.integrated_lufs - data.target_lufs);
      flLufsEl.className = `tele-val ${data.integrated_lufs <= -65 ? "" : lufsDiff <= 1.5 ? "good" : "warn"}`;
      flTpEl.className = `tele-val ${data.true_peak_dbtp > -1.0 ? "bad" : "good"}`;
      flClipEl.className = `tele-val ${data.clipped_samples > 0 ? "bad" : "good"}`;

      // Map -48..0 LUFS to 0..100% bar width
      const pct = Math.max(0, Math.min(100, ((data.integrated_lufs + 48) / 48) * 100));
      flLufsBar.style.width = `${pct.toFixed(1)}%`;

      // Render 5-Channel Fairlight Bus Rack
      flBusRack.innerHTML = "";
      for (const def of BUS_DEFS) {
        const st = data.audio_buses[def.id] ?? { gain_db: 0, muted: false };
        const strip = document.createElement("div");
        strip.className = `fl-strip ${st.muted ? "muted" : ""}`;
        strip.innerHTML = `
          <div class="fl-strip-hdr" style="border-top:2px solid ${def.color}">${def.label}</div>
          <div class="fl-strip-db mono">${st.gain_db >= 0 ? "+" : ""}${st.gain_db.toFixed(1)} dB</div>
          <div class="fl-fader-wrap">
            <input type="range" class="fl-fader" min="-36" max="12" step="0.5" value="${st.gain_db.toFixed(1)}" />
          </div>
          <button class="fl-mute-btn ${st.muted ? "active" : ""}" title="${def.label} stummschalten">M</button>
        `;
        const fader = strip.querySelector<HTMLInputElement>(".fl-fader")!;
        const dbLbl = strip.querySelector<HTMLElement>(".fl-strip-db")!;
        const mBtn = strip.querySelector<HTMLButtonElement>(".fl-mute-btn")!;

        let isMuted = st.muted;
        const commitBus = async () => {
          const g = Number(fader.value);
          try {
            await cb.fetchJson("/api/audio/bus", {
              method: "POST",
              body: JSON.stringify({ bus: def.id, gain_db: g, muted: isMuted }),
            });
            await cb.refreshAudioMix();
            await refreshFairlight();
          } catch (err) {
            flStatusEl.textContent = `Bus-Update fehlgeschlagen: ${String(err)}`;
          }
        };

        fader.addEventListener("input", () => {
          const v = Number(fader.value);
          dbLbl.textContent = `${v >= 0 ? "+" : ""}${v.toFixed(1)} dB`;
        });
        fader.addEventListener("change", () => void commitBus());
        fader.addEventListener("dblclick", () => {
          fader.value = "0.0";
          dbLbl.textContent = "+0.0 dB";
          void commitBus();
        });
        mBtn.addEventListener("click", () => {
          isMuted = !isMuted;
          void commitBus();
        });
        flBusRack.appendChild(strip);
      }
    } catch (err) {
      flStatusEl.textContent = `Messung fehlgeschlagen: ${String(err)}`;
    }
  }

  btnFlMeasure.addEventListener("click", () => void refreshFairlight());
  btnFlMaster.addEventListener("click", async () => {
    btnFlMaster.disabled = true;
    flStatusEl.textContent = "Analysiere & mastere nach EBU R128…";
    try {
      const res = await cb.fetchJson<AudioMasterResp>("/api/audio/master", {
        method: "POST",
        body: JSON.stringify({}),
      });
      flStatusEl.textContent = res.message;
      await cb.refreshState();
      await cb.refreshAudioMix();
      await refreshFairlight();
      cb.setStatusHint(res.message);
    } catch (err) {
      flStatusEl.textContent = `Mastering fehlgeschlagen: ${String(err)}`;
    } finally {
      btnFlMaster.disabled = false;
    }
  });

  // =========================================================================
  // 4. LIVE KI-REGIE-ASSISTENT (ADMIN-ROUTING + OFFLINE ENGINE)
  // =========================================================================
  const aiRouteBadge = document.getElementById("ai-route-badge") as HTMLElement;
  const aiOfflinePill = document.getElementById("ai-offline-pill") as HTMLElement;
  const aiRouteHint = document.getElementById("ai-route-hint") as HTMLElement;
  const aiChatLog = document.getElementById("ai-chat-log") as HTMLElement;
  const aiPromptInput = document.getElementById("ai-prompt-input") as HTMLTextAreaElement;
  const btnAiSend = document.getElementById("btn-ai-send") as HTMLButtonElement;
  const btnAiRouting = document.getElementById("btn-ai-open-routing") as HTMLButtonElement;

  async function refreshAiStatus() {
    try {
      const st = await cb.fetchJson<AiStatusResp>("/api/ai/status");
      aiRouteBadge.textContent = st.primary_ready
        ? `${st.primary_label} · ${st.primary_model || st.primary_provider}`
        : `Offline-Regie (${st.primary_label})`;
      aiRouteBadge.classList.toggle("live", st.primary_ready);
      aiOfflinePill.classList.toggle("hidden", !st.offline_mode_only);
      aiRouteHint.textContent = st.active_mode_hint;
    } catch {
      aiRouteBadge.textContent = "KI-Status unbekannt";
    }
  }

  function appendChatBubble(role: "user" | "assistant", html: string) {
    const div = document.createElement("div");
    div.className = `ai-msg ${role}`;
    div.innerHTML = html;
    aiChatLog.appendChild(div);
    aiChatLog.scrollTop = aiChatLog.scrollHeight;
  }

  async function sendAiPrompt(text?: string) {
    const prompt = (text ?? aiPromptInput.value).trim();
    if (!prompt) return;
    if (!text) aiPromptInput.value = "";

    appendChatBubble("user", `<div class="ai-msg-txt">${escapeHtml(prompt)}</div>`);
    btnAiSend.disabled = true;

    try {
      const res = await cb.fetchJson<AiChatResp>("/api/ai/chat", {
        method: "POST",
        body: JSON.stringify({
          prompt,
          playhead_tick: cb.getPlayheadTick(),
          selected_clip_id: cb.getSelectedClipId(),
        }),
      });
      const actionsHtml =
        res.actions.length > 0
          ? `<div class="ai-actions-list">${res.actions
              .map(
                (a) =>
                  `<div class="ai-act-row ${a.ok ? "ok" : "err"}"><span>${a.ok ? "✓" : "✕"}</span><span>${escapeHtml(a.summary)}</span></div>`,
              )
              .join("")}</div>`
          : "";
      const undoBtnHtml = res.project_changed
        ? `<button class="mini-btn ai-inline-undo" title="Diese KI-Aktion rückgängig machen">↶ Undo</button>`
        : "";
      const meta = `<div class="ai-msg-meta"><span>${escapeHtml(res.provider_label)} · ${Math.round(res.latency_ms)} ms</span>${undoBtnHtml}</div>`;
      appendChatBubble("assistant", `<div class="ai-msg-txt">${escapeHtml(res.reply)}</div>${actionsHtml}${meta}`);

      const lastBubble = aiChatLog.lastElementChild;
      const undoBtn = lastBubble?.querySelector<HTMLButtonElement>(".ai-inline-undo");
      if (undoBtn) {
        undoBtn.addEventListener("click", async () => {
          try {
            await cb.doUndo();
            await refreshFairlight();
          } catch (err) {
            cb.setStatusHint(`Undo fehlgeschlagen: ${String(err)}`);
          }
        });
      }

      if (res.project_changed) {
        await cb.refreshState();
        await cb.refreshAudioMix();
        await refreshFairlight();
      }
    } catch (err) {
      appendChatBubble("assistant", `<div class="ai-msg-txt err">Fehler: ${escapeHtml(String(err))}</div>`);
    } finally {
      btnAiSend.disabled = false;
    }
  }

  btnAiSend.addEventListener("click", () => void sendAiPrompt());
  aiPromptInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void sendAiPrompt();
    }
  });
  btnAiRouting.addEventListener("click", () => cb.openAdminRouting());

  document.querySelectorAll<HTMLButtonElement>(".ai-quick-chip").forEach((chip) => {
    chip.addEventListener("click", () => {
      const p = chip.dataset.prompt;
      if (p) void sendAiPrompt(p);
    });
  });

  // Initial welcome message in AI Director chat
  appendChatBubble(
    "assistant",
    `<div class="ai-msg-txt">Bereit für Regie-Befehle! Ich spreche direkt dein im Admin-Center konfiguriertes KI-Routing (Ollama / Cloud) und führe alle Schnitte, Übergänge, Gradings, Bauchbinden &amp; EBU-R128-Mastering atomar &amp; Undo-fähig aus.</div>`,
  );

  const isModalOpen = () =>
    !modal.classList.contains("hidden") || !fsModal.classList.contains("hidden");

  return {
    openProjectModal,
    closeProjectModal,
    isModalOpen,
    quickSaveProject,
    syncSelectedClip,
    refreshFairlight,
    refreshAiStatus,
  };
}
