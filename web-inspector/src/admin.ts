// AetherCut Studio — Full-Workspace Admin & KI-Configuration Center
// Manages Local & Cloud AI Models, Task Routing, Hardware/GPU, Broadcast Standards, Security & Paths.

const KEEP_SECRET_SENTINEL = "__KEEP_EXISTING_KEY__";

export type ModelLocation = "local" | "cloud";
export type AiProviderKind =
  | "local_file"
  | "ollama"
  | "lm_studio"
  | "llama_cpp"
  | "custom_local"
  | "gemini"
  | "open_ai"
  | "anthropic"
  | "open_router"
  | "deepgram"
  | "eleven_labs"
  | "custom_cloud";

export interface AiModelProfileView {
  id: string;
  label: string;
  location: ModelLocation;
  provider: AiProviderKind;
  roles: string[];
  model_name: string;
  base_url: string;
  local_path: string;
  api_key_env: string;
  api_key_masked: string;
  has_saved_key: boolean;
  env_key_present: boolean;
  license: string;
  commercial_safe: boolean;
  blocked_by_policy: boolean;
  estimated_vram_mb: number;
  estimated_size_mb: number;
  expected_sha256: string;
  enabled: boolean;
  builtin: boolean;
  notes: string;
  file_installed: boolean | null;
  file_size_mb: number | null;
}

interface DownloadJobView {
  job_id: string;
  model_id: string;
  model_label: string;
  status: "queued" | "downloading" | "verifying" | "extracting" | "completed" | "cancelled" | "failed";
  progress: number;
  downloaded_bytes: number;
  total_bytes: number;
  speed_mbps: number;
  target_path: string;
  sha256_actual: string | null;
  sha256_expected: string | null;
  sha256_verified: boolean | null;
  message: string;
  error: string | null;
}

interface ModelVerifyResult {
  model_id: string;
  installed: boolean;
  size_bytes: number;
  sha256_actual: string | null;
  sha256_expected: string | null;
  verified: boolean | null;
  target_path: string;
  message: string;
}

interface EditableModelProfile extends AiModelProfileView {
  /** Holds KEEP_SECRET_SENTINEL when unchanged, "" when cleared, or a newly typed secret */
  draft_api_key: string;
}

export interface TaskRouteSlot {
  primary_id: string;
  fallback_id: string;
}

export interface TaskRoutingConfig {
  llm_director: TaskRouteSlot;
  stt_transcribe: TaskRouteSlot;
  voice_enhance: TaskRouteSlot;
  translate_i18n: TaskRouteSlot;
  vision_pii: TaskRouteSlot;
  tts_voiceover: TaskRouteSlot;
}

export interface HardwareConfig {
  vram_budget_mb: number;
  decoder_pool_size: number;
  scrub_preview_width: number;
  prefer_hw_encoder: boolean;
  default_video_bitrate_mbps: number;
  default_audio_bitrate_kbps: number;
}

export interface BroadcastConfig {
  default_resolution: string;
  default_fps: number;
  output_colorspace: string;
  target_lufs: number;
  true_peak_dbtp: number;
  auto_duck_db: number;
  default_language: string;
  max_subtitle_cps: number;
  silence_min_ms: number;
}

export interface SecurityPathsConfig {
  strict_commercial_licenses: boolean;
  offline_local_only: boolean;
  require_pii_human_signoff: boolean;
  models_dir: string;
  exports_dir: string;
  uploads_dir: string;
}

export interface AdminPayload {
  config: {
    schema_version: number;
    config_path: string;
    models: AiModelProfileView[];
    routing: TaskRoutingConfig;
    hardware: HardwareConfig;
    broadcast: BroadcastConfig;
    security: SecurityPathsConfig;
  };
  system: {
    version: string;
    gpu_name: string;
    gpu_backend: string;
    active_vram_budget_mb: number;
    detected_encoders: string;
    active_project: string;
    revision_id: number;
    lgpl_clean: boolean;
  };
}

interface ProviderTestResult {
  ok: boolean;
  latency_ms: number;
  status_code: number | null;
  message: string;
  discovered_models: string[];
}

export interface AdminHooks {
  getToken: () => string;
  onClose: () => void;
  onConfigApplied: (cfg: AdminPayload["config"]) => void;
}

type AdminSection = "models" | "routing" | "hardware" | "broadcast" | "security";

const ROLE_META: Array<{ id: string; label: string }> = [
  { id: "llm", label: "Regie / Schnitt-LLM" },
  { id: "stt", label: "Sprache → Text (STT)" },
  { id: "voice_enhance", label: "Audio-Entrauschung" },
  { id: "gfx_web", label: "Web-Grafik Bridge" },
  { id: "translate", label: "Übersetzung (i18n)" },
  { id: "vision_pii", label: "Vision / PII-Scan" },
  { id: "tts", label: "Voiceover (TTS)" },
];

const PROVIDER_LABELS: Record<AiProviderKind, string> = {
  local_file: "Lokale Datei (.bin / .onnx / .gguf)",
  ollama: "Ollama (Lokal)",
  lm_studio: "LM Studio (Lokal)",
  llama_cpp: "llama.cpp Server (Lokal)",
  custom_local: "Eigener lokaler Server (OpenAI API)",
  gemini: "Google Gemini (Cloud)",
  open_ai: "OpenAI (Cloud)",
  anthropic: "Anthropic Claude (Cloud)",
  open_router: "OpenRouter (Cloud Gateway)",
  deepgram: "Deepgram (Cloud STT)",
  eleven_labs: "ElevenLabs (Cloud TTS)",
  custom_cloud: "Eigener Cloud-Endpoint (OpenAI API)",
};

const PROVIDER_DEFAULTS: Record<
  AiProviderKind,
  { location: ModelLocation; base_url: string; api_key_env: string; model_name: string; license: string }
> = {
  local_file: { location: "local", base_url: "", api_key_env: "", model_name: "model.bin", license: "MIT" },
  ollama: { location: "local", base_url: "http://127.0.0.1:11434", api_key_env: "", model_name: "qwen2.5:14b", license: "Apache-2.0" },
  lm_studio: { location: "local", base_url: "http://127.0.0.1:1234/v1", api_key_env: "", model_name: "local-model", license: "MIT" },
  llama_cpp: { location: "local", base_url: "http://127.0.0.1:8080/v1", api_key_env: "", model_name: "local-gguf", license: "MIT" },
  custom_local: { location: "local", base_url: "http://127.0.0.1:8000/v1", api_key_env: "", model_name: "custom-local", license: "MIT" },
  gemini: { location: "cloud", base_url: "https://generativelanguage.googleapis.com/v1beta", api_key_env: "GEMINI_API_KEY", model_name: "gemini-2.5-flash", license: "Commercial-API" },
  open_ai: { location: "cloud", base_url: "https://api.openai.com/v1", api_key_env: "OPENAI_API_KEY", model_name: "gpt-4.1-mini", license: "Commercial-API" },
  anthropic: { location: "cloud", base_url: "https://api.anthropic.com/v1", api_key_env: "ANTHROPIC_API_KEY", model_name: "claude-sonnet-4-5", license: "Commercial-API" },
  open_router: { location: "cloud", base_url: "https://openrouter.ai/api/v1", api_key_env: "OPENROUTER_API_KEY", model_name: "google/gemini-2.5-flash", license: "Commercial-API" },
  deepgram: { location: "cloud", base_url: "https://api.deepgram.com/v1", api_key_env: "DEEPGRAM_API_KEY", model_name: "nova-3", license: "Commercial-API" },
  eleven_labs: { location: "cloud", base_url: "https://api.elevenlabs.io/v1", api_key_env: "ELEVENLABS_API_KEY", model_name: "eleven_multilingual_v2", license: "Commercial-API" },
  custom_cloud: { location: "cloud", base_url: "https://api.example.com/v1", api_key_env: "CUSTOM_AI_API_KEY", model_name: "custom-model", license: "Commercial-API" },
};

const SECTION_META: Record<AdminSection, { title: string; desc: string }> = {
  models: {
    title: "1. KI-Modelle & Provider (Lokal & Cloud)",
    desc: "Verwalte lokale KI-Modelle (Whisper, Silero, DeepFilterNet, Ollama, LM Studio) und Cloud-APIs (Gemini, OpenAI, Anthropic, OpenRouter). API-Keys werden maskiert, ausschließlich lokal in aethercut.admin.json gespeichert und niemals ins Projekt-JSON geschrieben.",
  },
  routing: {
    title: "2. Aufgaben-Routing (Welche KI macht was?)",
    desc: "Lege für jede Produktionsaufgabe fest, welches Modell standardmäßig verwendet wird und welches als automatisches Fallback einspringt.",
  },
  hardware: {
    title: "3. Hardware, GPU & Performance",
    desc: "Steuere VRAM-Budget, Decoder-Pool (RAM-Schutz bei 16 GB), Scrub-Vorschau-Auflösung und Standard-Export-Bitraten für diesen Rechner.",
  },
  broadcast: {
    title: "4. Video-, Audio- & Broadcast-Standards",
    desc: "Definiere Standard-Format, Farbraum (Rec.709), EBU-R128-Lautheit (-16 / -23 LUFS), Auto-Ducking und Untertitel-QC-Grenzwerte.",
  },
  security: {
    title: "5. Sicherheit, Lizenzen & lokale Pfade",
    desc: "Aktiviere kommerzielle Lizenz-Prüfung, den DSGVO-Offline-Modus („Nur lokale KI“), PII-Freigabepflicht und passe lokale Arbeitsordner an.",
  },
};

export interface AdminController {
  load: () => Promise<void>;
  open: (section?: AdminSection) => Promise<void>;
  close: () => void;
  isOpen: () => boolean;
}

export function initAdminCenter(hooks: AdminHooks): AdminController {
  const adminWorkspace = document.getElementById("admin-workspace")!;
  const studioBody = document.getElementById("studio-body")!;
  const btnOpenAdmin = document.getElementById("btn-open-admin")!;
  const btnAdminClose = document.getElementById("btn-admin-close")!;
  const btnAdminSave = document.getElementById("btn-admin-save") as HTMLButtonElement;
  const btnAdminReset = document.getElementById("btn-admin-reset") as HTMLButtonElement;
  const btnAdminExportJson = document.getElementById("btn-admin-export-json") as HTMLButtonElement;
  const saveStatusEl = document.getElementById("admin-save-status")!;
  const secTitleEl = document.getElementById("admin-section-title")!;
  const secDescEl = document.getElementById("admin-section-desc")!;
  const contentEl = document.getElementById("admin-content")!;
  const navModelsMeta = document.getElementById("admin-nav-models-meta")!;

  let activeSection: AdminSection = "models";
  let modelFilter: "all" | "local" | "cloud" | "enabled" = "all";
  let expandedModelId: string | null = null;
  let dirty = false;
  let visible = false;

  let configPath = "aethercut.admin.json";
  let schemaVersion = 1;
  let models: EditableModelProfile[] = [];
  let routing: TaskRoutingConfig | null = null;
  let hardware: HardwareConfig | null = null;
  let broadcast: BroadcastConfig | null = null;
  let security: SecurityPathsConfig | null = null;
  let systemInfo: AdminPayload["system"] | null = null;

  const testResults = new Map<string, ProviderTestResult>();
  const testingIds = new Set<string>();
  const downloadJobs = new Map<string, DownloadJobView>();
  const verifyResults = new Map<string, ModelVerifyResult>();
  const verifyingIds = new Set<string>();
  let downloadPollTimer: number | null = null;
  let pollingInFlight = false;

  async function apiJson<T>(url: string, init?: RequestInit): Promise<T> {
    const token = hooks.getToken();
    const res = await fetch(url, {
      ...init,
      headers: {
        "Content-Type": "application/json",
        ...(token ? { "X-AetherCut-Token": token } : {}),
      },
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
    return (await res.json()) as T;
  }

  function setStatus(msg: string, cls: "" | "dirty" | "saved" | "err" = "") {
    saveStatusEl.textContent = msg;
    saveStatusEl.className = `admin-save-status ${cls}`;
  }

  function markDirty() {
    dirty = true;
    setStatus("Ungespeicherte Änderungen", "dirty");
  }

  function hydrateFromPayload(payload: AdminPayload) {
    configPath = payload.config.config_path;
    schemaVersion = payload.config.schema_version;
    models = payload.config.models.map((m) => ({
      ...m,
      draft_api_key: m.has_saved_key ? KEEP_SECRET_SENTINEL : "",
    }));
    routing = structuredClone(payload.config.routing);
    hardware = structuredClone(payload.config.hardware);
    broadcast = structuredClone(payload.config.broadcast);
    security = structuredClone(payload.config.security);
    systemInfo = payload.system;
    dirty = false;

    const localCnt = models.filter((m) => m.location === "local").length;
    const cloudCnt = models.filter((m) => m.location === "cloud").length;
    navModelsMeta.textContent = `${localCnt} Lokal · ${cloudCnt} Cloud`;

    document.getElementById("adm-sys-gpu")!.textContent = systemInfo.gpu_name;
    document.getElementById("adm-sys-enc")!.textContent = systemInfo.detected_encoders;
    document.getElementById("adm-sys-vram")!.textContent = `${systemInfo.active_vram_budget_mb} MB`;

    hooks.onConfigApplied(payload.config);
    if (visible) renderCurrentSection();
  }

  function buildSavePayload() {
    return {
      schema_version: schemaVersion,
      models: models.map((m) => ({
        id: m.id,
        label: m.label,
        location: m.location,
        provider: m.provider,
        roles: m.roles,
        model_name: m.model_name,
        base_url: m.base_url,
        local_path: m.local_path,
        api_key_env: m.api_key_env,
        api_key: m.draft_api_key,
        license: m.license,
        estimated_vram_mb: m.estimated_vram_mb,
        estimated_size_mb: m.estimated_size_mb,
        expected_sha256: m.expected_sha256,
        enabled: m.enabled,
        builtin: m.builtin,
        notes: m.notes,
      })),
      routing,
      hardware,
      broadcast,
      security,
    };
  }

  async function loadConfig() {
    try {
      const payload = await apiJson<AdminPayload>("/api/admin/config");
      hydrateFromPayload(payload);
      setStatus("Geladen", "");
    } catch (err) {
      setStatus(`Ladefehler: ${String(err)}`, "err");
    }
  }

  async function saveConfig() {
    if (!routing || !hardware || !broadcast || !security) return;
    btnAdminSave.disabled = true;
    setStatus("Speichere…", "dirty");
    try {
      const payload = await apiJson<AdminPayload>("/api/admin/config", {
        method: "POST",
        body: JSON.stringify(buildSavePayload()),
      });
      hydrateFromPayload(payload);
      setStatus("Gespeichert ✓", "saved");
    } catch (err) {
      setStatus(`Fehler: ${String(err)}`, "err");
    } finally {
      btnAdminSave.disabled = false;
    }
  }

  async function resetConfig() {
    const ok = window.confirm(
      "Alle Admin-Einstellungen auf Werkseinstellungen zurücksetzen? (Eigene Profile und gespeicherte API-Keys werden dabei entfernt.)",
    );
    if (!ok) return;
    try {
      const payload = await apiJson<AdminPayload>("/api/admin/reset", { method: "POST" });
      testResults.clear();
      expandedModelId = null;
      hydrateFromPayload(payload);
      setStatus("Zurückgesetzt ✓", "saved");
    } catch (err) {
      setStatus(`Reset-Fehler: ${String(err)}`, "err");
    }
  }

  function exportSafeJson() {
    const raw = buildSavePayload();
    const safe = {
      ...raw,
      models: raw.models.map((m) => ({ ...m, api_key: "" })),
    };
    const blob = new Blob([JSON.stringify(safe, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "aethercut-admin-config-ohne-keys.json";
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 4000);
    setStatus("JSON exportiert (ohne API-Keys)", "saved");
  }

  function stopDownloadPoll() {
    if (downloadPollTimer !== null) {
      window.clearInterval(downloadPollTimer);
      downloadPollTimer = null;
    }
  }

  function isJobActive(j: DownloadJobView): boolean {
    return (
      j.status === "queued" ||
      j.status === "downloading" ||
      j.status === "verifying" ||
      j.status === "extracting"
    );
  }

  async function pollDownloadsOnce() {
    if (pollingInFlight) return;
    pollingInFlight = true;
    try {
      const res = await apiJson<{ jobs: DownloadJobView[] }>("/api/admin/models/downloads");
      let anyActive = false;
      let anyJustCompleted = false;
      for (const job of res.jobs) {
        const prev = downloadJobs.get(job.model_id);
        if (prev && isJobActive(prev) && job.status === "completed") {
          anyJustCompleted = true;
          const m = models.find((x) => x.id === job.model_id);
          if (m) {
            m.file_installed = true;
            m.file_size_mb = Math.round((job.downloaded_bytes / (1024 * 1024)) * 10) / 10;
          }
        }
        downloadJobs.set(job.model_id, job);
        if (isJobActive(job)) anyActive = true;
      }
      if (anyActive) {
        ensureDownloadPolling();
      } else {
        stopDownloadPoll();
      }
      if (anyJustCompleted && !dirty) {
        await loadConfig();
      } else if (visible && activeSection === "models") {
        // Avoid stealing caret/focus when the user is actively typing inside an expanded model editor
        const activeEl = document.activeElement;
        const editingInside =
          activeEl instanceof HTMLElement &&
          contentEl.contains(activeEl) &&
          (activeEl.tagName === "INPUT" ||
            activeEl.tagName === "TEXTAREA" ||
            activeEl.tagName === "SELECT");
        if (!editingInside) {
          renderCurrentSection();
        }
      }
    } catch {
      stopDownloadPoll();
    } finally {
      pollingInFlight = false;
    }
  }

  function ensureDownloadPolling() {
    if (downloadPollTimer !== null) return;
    downloadPollTimer = window.setInterval(() => {
      void pollDownloadsOnce();
    }, 500);
  }

  async function startModelDownload(m: EditableModelProfile) {
    try {
      const res = await apiJson<{ job: DownloadJobView }>("/api/admin/models/download", {
        method: "POST",
        body: JSON.stringify({
          model_id: m.id,
          expected_sha256: m.expected_sha256 || undefined,
          base_url: m.base_url || undefined,
          local_path: m.local_path || undefined,
        }),
      });
      downloadJobs.set(m.id, res.job);
      ensureDownloadPolling();
      renderCurrentSection();
    } catch (err) {
      downloadJobs.set(m.id, {
        job_id: "",
        model_id: m.id,
        model_label: m.label,
        status: "failed",
        progress: 0,
        downloaded_bytes: 0,
        total_bytes: 0,
        speed_mbps: 0,
        target_path: m.local_path,
        sha256_actual: null,
        sha256_expected: m.expected_sha256 || null,
        sha256_verified: null,
        message: String(err),
        error: String(err),
      });
      renderCurrentSection();
    }
  }

  async function cancelModelDownload(jobId: string) {
    if (!jobId) return;
    try {
      await apiJson(`/api/admin/models/download/${encodeURIComponent(jobId)}/cancel`, {
        method: "POST",
      });
      await pollDownloadsOnce();
    } catch (err) {
      setStatus(`Abbruchfehler: ${String(err)}`, "err");
    }
  }

  async function verifyModelSha(m: EditableModelProfile) {
    verifyingIds.add(m.id);
    renderCurrentSection();
    try {
      const res = await apiJson<ModelVerifyResult>("/api/admin/models/verify", {
        method: "POST",
        body: JSON.stringify({
          model_id: m.id,
          expected_sha256: m.expected_sha256 || undefined,
          local_path: m.local_path || undefined,
        }),
      });
      verifyResults.set(m.id, res);
    } catch (err) {
      verifyResults.set(m.id, {
        model_id: m.id,
        installed: false,
        size_bytes: 0,
        sha256_actual: null,
        sha256_expected: m.expected_sha256 || null,
        verified: false,
        target_path: m.local_path,
        message: String(err),
      });
    } finally {
      verifyingIds.delete(m.id);
      renderCurrentSection();
    }
  }

  async function deleteLocalModel(m: EditableModelProfile) {
    if (!window.confirm(`Lokale Modelldatei „${m.local_path}“ wirklich von der Festplatte löschen?`)) {
      return;
    }
    try {
      await apiJson("/api/admin/models/delete", {
        method: "POST",
        body: JSON.stringify({ model_id: m.id, local_path: m.local_path || undefined }),
      });
      downloadJobs.delete(m.id);
      verifyResults.delete(m.id);
      m.file_installed = false;
      m.file_size_mb = null;
      setStatus(`Modelldatei ${m.local_path} entfernt`, "saved");
      renderCurrentSection();
    } catch (err) {
      setStatus(`Löschfehler: ${String(err)}`, "err");
    }
  }

  async function runProviderTest(m: EditableModelProfile) {
    testingIds.add(m.id);
    renderCurrentSection();
    try {
      const res = await apiJson<ProviderTestResult>("/api/admin/test_provider", {
        method: "POST",
        body: JSON.stringify({
          profile: {
            id: m.id,
            label: m.label,
            location: m.location,
            provider: m.provider,
            roles: m.roles,
            model_name: m.model_name,
            base_url: m.base_url,
            local_path: m.local_path,
            api_key_env: m.api_key_env,
            api_key: m.draft_api_key,
            license: m.license,
            estimated_vram_mb: m.estimated_vram_mb,
            enabled: m.enabled,
            builtin: m.builtin,
            notes: m.notes,
          },
        }),
      });
      testResults.set(m.id, res);
    } catch (err) {
      testResults.set(m.id, {
        ok: false,
        latency_ms: 0,
        status_code: null,
        message: String(err),
        discovered_models: [],
      });
    } finally {
      testingIds.delete(m.id);
      renderCurrentSection();
    }
  }

  function addNewProfile(provider: AiProviderKind) {
    const def = PROVIDER_DEFAULTS[provider];
    const uid = `${def.location}_${provider}_${Date.now().toString(36).slice(-4)}`;
    const roles =
      provider === "deepgram"
        ? ["stt"]
        : provider === "eleven_labs"
          ? ["tts"]
          : provider === "local_file"
            ? ["stt"]
            : ["llm", "translate"];

    const fresh: EditableModelProfile = {
      id: uid,
      label: `Neu: ${PROVIDER_LABELS[provider]}`,
      location: def.location,
      provider,
      roles,
      model_name: def.model_name,
      base_url: def.base_url,
      local_path: provider === "local_file" ? "mein_modell.bin" : "",
      api_key_env: def.api_key_env,
      api_key_masked: "",
      has_saved_key: false,
      env_key_present: false,
      draft_api_key: "",
      license: def.license,
      commercial_safe: true,
      blocked_by_policy: false,
      estimated_vram_mb: def.location === "local" ? 1500 : 0,
      estimated_size_mb: 0,
      expected_sha256: "",
      enabled: true,
      builtin: false,
      notes: "",
      file_installed: provider === "local_file" ? false : null,
      file_size_mb: null,
    };
    models.unshift(fresh);
    expandedModelId = fresh.id;
    modelFilter = "all";
    markDirty();
    renderCurrentSection();
  }

  function isNonCommercialLicense(license: string): boolean {
    const lower = license.toLowerCase();
    const withoutLgpl = lower.replace(/lgpl/g, "").replace(/lesser gpl/g, "");
    return (
      withoutLgpl.includes("non-commercial") ||
      withoutLgpl.includes("noncommercial") ||
      withoutLgpl.includes("cc-by-nc") ||
      withoutLgpl.includes("gpl")
    );
  }

  function isBlockedNow(m: EditableModelProfile): boolean {
    if (!security) return false;
    const nc = isNonCommercialLicense(m.license);
    return (security.strict_commercial_licenses && nc) || (security.offline_local_only && m.location === "cloud");
  }

  function renderCurrentSection() {
    const meta = SECTION_META[activeSection];
    secTitleEl.textContent = meta.title;
    secDescEl.textContent = meta.desc;
    document.querySelectorAll<HTMLButtonElement>("[data-admin-sec]").forEach((b) => {
      b.classList.toggle("active", b.dataset.adminSec === activeSection);
    });
    contentEl.innerHTML = "";

    if (!routing || !hardware || !broadcast || !security) {
      contentEl.innerHTML = `<div class="admin-banner">Konfiguration wird geladen…</div>`;
      return;
    }

    if (activeSection === "models") renderModelsSection();
    else if (activeSection === "routing") renderRoutingSection();
    else if (activeSection === "hardware") renderHardwareSection();
    else if (activeSection === "broadcast") renderBroadcastSection();
    else if (activeSection === "security") renderSecuritySection();
  }

  // --------------------------------------------------------------------------
  // SECTION 1: KI-MODELLE & PROVIDER (LOKAL + CLOUD)
  // --------------------------------------------------------------------------
  function renderModelsSection() {
    if (security?.offline_local_only) {
      const b = document.createElement("div");
      b.className = "admin-banner warn";
      b.innerHTML = `<strong>Offline-Modus („Nur lokale KI“) ist aktiv:</strong> Alle Cloud-Provider sind derzeit gesperrt. Du kannst den Modus unter <em>5. Sicherheit, Lizenzen &amp; Pfade</em> umschalten.`;
      contentEl.appendChild(b);
    }

    const toolbar = document.createElement("div");
    toolbar.className = "admin-toolbar-row";

    const filters = document.createElement("div");
    filters.className = "admin-filter-pills";
    const filterDefs: Array<[typeof modelFilter, string]> = [
      ["all", `Alle (${models.length})`],
      ["local", `Lokal (${models.filter((m) => m.location === "local").length})`],
      ["cloud", `Cloud (${models.filter((m) => m.location === "cloud").length})`],
      ["enabled", `Aktiv (${models.filter((m) => m.enabled && !isBlockedNow(m)).length})`],
    ];
    for (const [fKey, fLbl] of filterDefs) {
      const btn = document.createElement("button");
      btn.className = `adm-pill ${modelFilter === fKey ? "active" : ""}`;
      btn.textContent = fLbl;
      btn.addEventListener("click", () => {
        modelFilter = fKey;
        renderCurrentSection();
      });
      filters.appendChild(btn);
    }

    const addGroup = document.createElement("div");
    addGroup.className = "admin-add-btns";
    const addSpecs: Array<[AiProviderKind, string]> = [
      ["ollama", "+ Lokaler Server (Ollama / LM Studio)"],
      ["local_file", "+ Lokale Modelldatei"],
      ["gemini", "+ Cloud-Provider (Gemini / OpenAI / …)"],
    ];
    for (const [prov, lbl] of addSpecs) {
      const b = document.createElement("button");
      b.className = "studio-btn";
      b.textContent = lbl;
      b.addEventListener("click", () => addNewProfile(prov));
      addGroup.appendChild(b);
    }

    toolbar.appendChild(filters);
    toolbar.appendChild(addGroup);
    contentEl.appendChild(toolbar);

    const grid = document.createElement("div");
    grid.className = "admin-models-grid";

    const visibleModels = models.filter((m) => {
      if (modelFilter === "local") return m.location === "local";
      if (modelFilter === "cloud") return m.location === "cloud";
      if (modelFilter === "enabled") return m.enabled && !isBlockedNow(m);
      return true;
    });

    for (const m of visibleModels) {
      const blocked = isBlockedNow(m);
      const isExpanded = expandedModelId === m.id;
      const card = document.createElement("div");
      card.className = `model-card loc-${m.location} ${blocked ? "blocked" : ""} ${!m.enabled ? "disabled-card" : ""}`;

      // Status badge
      let statusBadge = "";
      if (blocked) {
        statusBadge = `<span class="mc-badge lic-nc">GESPERRT</span>`;
      } else if (m.provider === "local_file") {
        statusBadge = m.file_installed
          ? `<span class="mc-badge status-ok">INSTALLIERT${m.file_size_mb ? ` (${m.file_size_mb} MB)` : ""}</span>`
          : `<span class="mc-badge status-warn">DATEI FEHLT</span>`;
      } else if (m.location === "cloud") {
        const hasKey = (m.draft_api_key && m.draft_api_key !== "") || m.env_key_present;
        statusBadge = hasKey
          ? `<span class="mc-badge status-ok">${m.env_key_present && !m.draft_api_key ? `ENV: ${escapeHtml(m.api_key_env)}` : "API-KEY BEREIT"}</span>`
          : `<span class="mc-badge status-warn">KEIN API-KEY</span>`;
      } else {
        statusBadge = `<span class="mc-badge status-ok">LOKAL-SERVER</span>`;
      }

      const licCls = isNonCommercialLicense(m.license) ? "lic-nc" : "lic-ok";
      const baseDirDisp =
        m.id === "chrome-headless-shell" || m.roles.includes("gfx_web")
          ? "third_party/chromium"
          : security!.models_dir;
      const targetSub =
        m.provider === "local_file"
          ? `${baseDirDisp}/${m.local_path} · ${m.estimated_vram_mb > 0 ? `${m.estimated_vram_mb} MB VRAM` : "CPU (0 MB VRAM)"}`
          : `${m.model_name} @ ${m.base_url}`;

      const head = document.createElement("div");
      head.className = "mc-head";
      head.innerHTML = `
        <div class="mc-title-wrap">
          <div class="mc-badges">
            <span class="mc-badge ${m.location}">${m.location === "local" ? "LOKAL" : "CLOUD"}</span>
            <span class="mc-badge ${licCls}">${escapeHtml(m.license)}</span>
            ${statusBadge}
          </div>
          <div class="mc-name">${escapeHtml(m.label)}</div>
          <div class="mc-sub">${escapeHtml(targetSub)}</div>
        </div>
        <label class="big-switch" title="Modell aktivieren / deaktivieren">
          <input type="checkbox" ${m.enabled ? "checked" : ""} />
          <span>${m.enabled ? "AN" : "AUS"}</span>
        </label>
      `;
      const enChk = head.querySelector<HTMLInputElement>("input[type='checkbox']")!;
      enChk.addEventListener("change", () => {
        m.enabled = enChk.checked;
        markDirty();
        renderCurrentSection();
      });
      card.appendChild(head);

      if (m.notes) {
        const notesEl = document.createElement("div");
        notesEl.className = "mc-notes";
        notesEl.textContent = m.notes;
        card.appendChild(notesEl);
      }

      const rolesEl = document.createElement("div");
      rolesEl.className = "mc-roles";
      for (const r of m.roles) {
        const rMeta = ROLE_META.find((x) => x.id === r);
        const tag = document.createElement("span");
        tag.className = "role-tag";
        tag.textContent = rMeta ? rMeta.label : r;
        rolesEl.appendChild(tag);
      }
      card.appendChild(rolesEl);

      // Test output box (if tested)
      const tRes = testResults.get(m.id);
      if (tRes) {
        const box = document.createElement("div");
        box.className = `mc-test-out ${tRes.ok ? "ok" : "fail"}`;
        box.textContent = tRes.message;
        if (tRes.discovered_models.length > 0) {
          const chips = document.createElement("div");
          chips.className = "discovered-chips";
          const hint = document.createElement("span");
          hint.style.fontSize = "9.5px";
          hint.style.color = "var(--text-dim)";
          hint.style.width = "100%";
          hint.textContent = "Erkannte Modelle (Klick übernimmt Modell-ID):";
          chips.appendChild(hint);
          for (const dm of tRes.discovered_models.slice(0, 12)) {
            const chip = document.createElement("button");
            chip.className = "disc-chip";
            chip.textContent = dm;
            chip.addEventListener("click", () => {
              m.model_name = dm;
              markDirty();
              renderCurrentSection();
            });
            chips.appendChild(chip);
          }
          box.appendChild(chips);
        }
        card.appendChild(box);
      }

      // 1-Click Download live progress / SHA-256 verification status box
      const dlJob = downloadJobs.get(m.id);
      if (dlJob) {
        const dlBox = document.createElement("div");
        const active = isJobActive(dlJob);
        const cls =
          dlJob.status === "completed"
            ? "ok"
            : dlJob.status === "failed" || dlJob.status === "cancelled"
              ? "fail"
              : "active";
        dlBox.className = `mc-dl-box ${cls}`;
        const pct = Math.round(Math.max(0, Math.min(1, dlJob.progress)) * 100);
        const topRow = document.createElement("div");
        topRow.className = "mc-dl-top";
        const msgSpan = document.createElement("span");
        msgSpan.textContent = dlJob.message;
        const pctSpan = document.createElement("span");
        pctSpan.className = "mono";
        pctSpan.textContent = active ? `${pct}%` : dlJob.status.toUpperCase();
        topRow.appendChild(msgSpan);
        topRow.appendChild(pctSpan);
        dlBox.appendChild(topRow);

        if (active) {
          const track = document.createElement("div");
          track.className = "mc-dl-track";
          const fill = document.createElement("div");
          fill.className = "mc-dl-fill";
          fill.style.width = `${pct}%`;
          track.appendChild(fill);
          dlBox.appendChild(track);
        }
        if (dlJob.sha256_actual) {
          const shaLine = document.createElement("div");
          shaLine.className = "mc-dl-sha mono";
          shaLine.title = dlJob.sha256_actual;
          shaLine.textContent = `SHA-256: ${dlJob.sha256_actual}`;
          dlBox.appendChild(shaLine);
        }
        card.appendChild(dlBox);
      }

      const vRes = verifyResults.get(m.id);
      if (vRes) {
        const vBox = document.createElement("div");
        vBox.className = `mc-test-out ${vRes.verified === false || !vRes.installed ? "fail" : "ok"}`;
        vBox.textContent = vRes.message;
        if (vRes.sha256_actual) {
          vBox.title = `SHA-256: ${vRes.sha256_actual}`;
        }
        card.appendChild(vBox);
      }

      // Expanded inline editor
      if (isExpanded) {
        card.appendChild(buildModelEditor(m));
      }

      // Action bar
      const actions = document.createElement("div");
      actions.className = "mc-actions";

      const leftActs = document.createElement("div");
      leftActs.className = "mc-actions-left";

      if (m.provider === "local_file") {
        const dlActive = dlJob ? isJobActive(dlJob) : false;
        if (dlActive && dlJob) {
          const btnCancel = document.createElement("button");
          btnCancel.className = "studio-btn danger";
          btnCancel.textContent = "Abbrechen";
          btnCancel.addEventListener("click", () => void cancelModelDownload(dlJob.job_id));
          leftActs.appendChild(btnCancel);
        } else {
          const btnDl = document.createElement("button");
          btnDl.className = `studio-btn ${m.file_installed ? "" : "accent"}`;
          const offlineBlocked = Boolean(security?.offline_local_only);
          btnDl.disabled = blocked || offlineBlocked || !m.base_url.trim();
          const szHint = m.estimated_size_mb > 0 ? ` (~${m.estimated_size_mb} MB)` : "";
          btnDl.textContent = m.file_installed ? "↻ Neu laden" : `⬇ Herunterladen${szHint}`;
          btnDl.title = blocked
            ? "Durch Lizenz-Richtlinie gesperrt"
            : offlineBlocked
              ? "Offline-Modus ist aktiv"
              : "1-Klick-Download inkl. SHA-256-Prüfung starten";
          btnDl.addEventListener("click", () => void startModelDownload(m));
          leftActs.appendChild(btnDl);

          if (m.file_installed) {
            const btnSha = document.createElement("button");
            btnSha.className = "studio-btn";
            btnSha.disabled = verifyingIds.has(m.id);
            btnSha.textContent = verifyingIds.has(m.id) ? "SHA-256…" : "SHA-256";
            btnSha.title = "SHA-256-Prüfsumme berechnen & verifizieren";
            btnSha.addEventListener("click", () => void verifyModelSha(m));
            leftActs.appendChild(btnSha);

            const btnRmFile = document.createElement("button");
            btnRmFile.className = "studio-btn danger";
            btnRmFile.textContent = "🗑";
            btnRmFile.title = "Lokale Modelldatei löschen";
            btnRmFile.addEventListener("click", () => void deleteLocalModel(m));
            leftActs.appendChild(btnRmFile);
          }
        }
      } else {
        const btnTest = document.createElement("button");
        btnTest.className = "studio-btn";
        btnTest.disabled = testingIds.has(m.id);
        btnTest.textContent = testingIds.has(m.id) ? "Prüfe…" : "Verbindung testen";
        btnTest.addEventListener("click", () => void runProviderTest(m));
        leftActs.appendChild(btnTest);
      }

      const rightActs = document.createElement("div");
      rightActs.className = "mc-actions-right";

      const btnEdit = document.createElement("button");
      btnEdit.className = `studio-btn ${isExpanded ? "accent" : ""}`;
      btnEdit.textContent = isExpanded ? "Fertig" : "Konfigurieren";
      btnEdit.addEventListener("click", () => {
        expandedModelId = isExpanded ? null : m.id;
        renderCurrentSection();
      });
      rightActs.appendChild(btnEdit);

      if (!m.builtin) {
        const btnDel = document.createElement("button");
        btnDel.className = "studio-btn danger";
        btnDel.textContent = "Entfernen";
        btnDel.addEventListener("click", () => {
          models = models.filter((x) => x.id !== m.id);
          if (expandedModelId === m.id) expandedModelId = null;
          markDirty();
          renderCurrentSection();
        });
        rightActs.appendChild(btnDel);
      }

      actions.appendChild(leftActs);
      actions.appendChild(rightActs);
      card.appendChild(actions);

      grid.appendChild(card);
    }

    contentEl.appendChild(grid);
  }

  function buildModelEditor(m: EditableModelProfile): HTMLElement {
    const ed = document.createElement("div");
    ed.className = "mc-editor";

    const fg = document.createElement("div");
    fg.className = "adm-form-grid";

    // Label
    fg.appendChild(
      mkTextField("Anzeigename", m.label, (v) => {
        m.label = v;
        markDirty();
      }),
    );

    // Provider select
    const provField = document.createElement("div");
    provField.className = "adm-field";
    provField.innerHTML = `<label>Provider-Typ</label>`;
    const provSel = document.createElement("select");
    provSel.className = "studio-select full";
    for (const [pk, plbl] of Object.entries(PROVIDER_LABELS)) {
      const o = document.createElement("option");
      o.value = pk;
      o.textContent = plbl;
      if (pk === m.provider) o.selected = true;
      provSel.appendChild(o);
    }
    provSel.addEventListener("change", () => {
      const next = provSel.value as AiProviderKind;
      const def = PROVIDER_DEFAULTS[next];
      m.provider = next;
      m.location = def.location;
      if (!m.builtin) {
        m.base_url = def.base_url;
        m.api_key_env = def.api_key_env;
        m.model_name = def.model_name;
        m.license = def.license;
      }
      markDirty();
      renderCurrentSection();
    });
    provField.appendChild(provSel);
    fg.appendChild(provField);

    // Model Name
    fg.appendChild(
      mkTextField(
        "Modell-ID / Name",
        m.model_name,
        (v) => {
          m.model_name = v;
          markDirty();
        },
        "z. B. gemini-2.5-flash, gpt-4.1-mini, qwen2.5:14b",
      ),
    );

    // License
    const licField = document.createElement("div");
    licField.className = "adm-field";
    licField.innerHTML = `<label>Lizenz</label>`;
    const licSel = document.createElement("select");
    licSel.className = "studio-select full";
    for (const l of ["MIT", "Apache-2.0", "CC-BY-4.0", "Commercial-API", "Non-Commercial"]) {
      const o = document.createElement("option");
      o.value = l;
      o.textContent = l;
      if (l === m.license) o.selected = true;
      licSel.appendChild(o);
    }
    licSel.addEventListener("change", () => {
      m.license = licSel.value;
      markDirty();
      renderCurrentSection();
    });
    licField.appendChild(licSel);
    fg.appendChild(licField);

    if (m.provider === "local_file") {
      const pathF = mkTextField(
        "Lokaler Dateipfad (relativ zum Modell-Ordner oder absolut)",
        m.local_path,
        (v) => {
          m.local_path = v;
          markDirty();
        },
        "z. B. ggml-large-v3-turbo-q5_0.bin oder D:\\Models\\mein.onnx",
      );
      pathF.classList.add("span2");
      fg.appendChild(pathF);

      fg.appendChild(
        mkNumField("VRAM-Bedarf (MB, 0 = CPU)", m.estimated_vram_mb, 0, 24000, 64, (v) => {
          m.estimated_vram_mb = v;
          markDirty();
        }),
      );
      fg.appendChild(
        mkTextField("Download-Quelle (URL)", m.base_url, (v) => {
          m.base_url = v;
          markDirty();
        }),
      );
      const shaF = mkTextField(
        "Erwarteter SHA-256 Hash (optional, 64 Hex-Zeichen — bricht bei Abweichung ab)",
        m.expected_sha256,
        (v) => {
          m.expected_sha256 = v.trim();
          markDirty();
        },
        "leer = SHA-256 berechnen & anzeigen; 64 Hex = strikte Verifizierung",
      );
      shaF.classList.add("span2");
      fg.appendChild(shaF);
    } else {
      const urlF = mkTextField(
        "Endpoint Base-URL",
        m.base_url,
        (v) => {
          m.base_url = v;
          markDirty();
        },
        m.location === "local" ? "z. B. http://127.0.0.1:11434" : "z. B. https://api.openai.com/v1",
      );
      urlF.classList.add("span2");
      fg.appendChild(urlF);

      if (m.location === "cloud") {
        // API Key password field with keep-sentinel handling
        const keyF = document.createElement("div");
        keyF.className = "adm-field";
        const keyPlaceholder =
          m.draft_api_key === KEEP_SECRET_SENTINEL && m.api_key_masked
            ? `Gespeichert (${m.api_key_masked}) — neu tippen zum Überschreiben`
            : "API-Key hier einfügen (optional, falls Env-Var gesetzt)";
        keyF.innerHTML = `<label>API-Key (wird nur lokal gespeichert)</label>`;
        const keyRow = document.createElement("div");
        keyRow.style.display = "flex";
        keyRow.style.gap = "4px";
        const keyInp = document.createElement("input");
        keyInp.type = "password";
        keyInp.className = "studio-text-input";
        keyInp.placeholder = keyPlaceholder;
        keyInp.value = m.draft_api_key === KEEP_SECRET_SENTINEL ? "" : m.draft_api_key;
        keyInp.addEventListener("input", () => {
          m.draft_api_key = keyInp.value.trim();
          markDirty();
        });
        keyRow.appendChild(keyInp);
        if (m.has_saved_key || m.draft_api_key) {
          const clr = document.createElement("button");
          clr.className = "mini-btn";
          clr.textContent = "Löschen";
          clr.title = "Gespeicherten API-Key entfernen";
          clr.addEventListener("click", () => {
            m.draft_api_key = "";
            m.has_saved_key = false;
            m.api_key_masked = "";
            markDirty();
            renderCurrentSection();
          });
          keyRow.appendChild(clr);
        }
        keyF.appendChild(keyRow);
        fg.appendChild(keyF);

        fg.appendChild(
          mkTextField(
            `Umgebungsvariable ${m.env_key_present ? "(AKTIV ✓)" : "(optional)"}`,
            m.api_key_env,
            (v) => {
              m.api_key_env = v.trim();
              markDirty();
            },
            "Falls gesetzt, muss kein Key gespeichert werden (z. B. GEMINI_API_KEY).",
          ),
        );
      } else {
        fg.appendChild(
          mkNumField("Geschätzter VRAM-Bedarf (MB)", m.estimated_vram_mb, 0, 24000, 128, (v) => {
            m.estimated_vram_mb = v;
            markDirty();
          }),
        );
      }
    }

    // Roles checkboxes
    const roleF = document.createElement("div");
    roleF.className = "adm-field span2";
    roleF.innerHTML = `<label>Geeignete Aufgaben (Rollen)</label>`;
    const rRow = document.createElement("div");
    rRow.className = "role-check-row";
    for (const r of ROLE_META) {
      const pill = document.createElement("label");
      pill.className = "role-check-pill";
      const chk = document.createElement("input");
      chk.type = "checkbox";
      chk.checked = m.roles.includes(r.id);
      chk.addEventListener("change", () => {
        if (chk.checked && !m.roles.includes(r.id)) m.roles.push(r.id);
        else if (!chk.checked) m.roles = m.roles.filter((x) => x !== r.id);
        markDirty();
      });
      pill.appendChild(chk);
      pill.appendChild(document.createTextNode(r.label));
      rRow.appendChild(pill);
    }
    roleF.appendChild(rRow);
    fg.appendChild(roleF);

    // Notes
    const notesF = mkTextField("Notiz / Beschreibung", m.notes, (v) => {
      m.notes = v;
      markDirty();
    });
    notesF.classList.add("span2");
    fg.appendChild(notesF);

    ed.appendChild(fg);
    return ed;
  }

  // --------------------------------------------------------------------------
  // SECTION 2: AUFGABEN-ROUTING
  // --------------------------------------------------------------------------
  function renderRoutingSection() {
    const slots: Array<{
      key: keyof TaskRoutingConfig;
      role: string;
      title: string;
      desc: string;
    }> = [
      {
        key: "llm_director",
        role: "llm",
        title: "Regie & Schnitt-Assistent (LLM)",
        desc: "Plant Schnitte, Kapitel, Lower-Thirds, Retake-Auswahl und setzt Review-Pins um.",
      },
      {
        key: "stt_transcribe",
        role: "stt",
        title: "Sprache-zu-Text / Transkription (STT)",
        desc: "Erstellt zeitgenaue Transkripte, erkennt Füllwörter („ähm“) und generiert SRT/WebVTT.",
      },
      {
        key: "voice_enhance",
        role: "voice_enhance",
        title: "Audio-Entrauschung & Sprach-Mastering",
        desc: "Entfernt Hintergrundrauschen und Raumhall vor dem EBU-R128-Mastering.",
      },
      {
        key: "translate_i18n",
        role: "translate",
        title: "Übersetzung & mehrsprachige Varianten (i18n)",
        desc: "Übersetzt Untertitel, Kapitelkarten und @i18n-Texte für z. B. DE → EN Branches.",
      },
      {
        key: "vision_pii",
        role: "vision_pii",
        title: "Vision, Bildanalyse & PII-Erkennung",
        desc: "Erkennt sensible Daten (E-Mails, API-Keys) in Screencasts und analysiert Bildkomposition.",
      },
      {
        key: "tts_voiceover",
        role: "tts",
        title: "KI-Voiceover / Sprachausgabe (TTS)",
        desc: "Generiert optional eingesprochene Erklärtexte oder fremdsprachige Tonspuren.",
      },
    ];

    const grid = document.createElement("div");
    grid.className = "admin-cards-grid";

    for (const s of slots) {
      const slot = routing![s.key];
      const card = document.createElement("div");
      card.className = "admin-card";
      card.innerHTML = `
        <div class="admin-card-hdr">
          <div class="admin-card-title">${s.title}</div>
        </div>
        <div class="admin-card-desc">${s.desc}</div>
      `;

      const matching = models.filter((m) => m.roles.includes(s.role) || m.id === slot.primary_id || m.id === slot.fallback_id);

      const mkSelect = (lbl: string, currentVal: string, allowEmpty: boolean, onChange: (v: string) => void) => {
        const wrap = document.createElement("div");
        wrap.className = "adm-field";
        wrap.innerHTML = `<label>${lbl}</label>`;
        const sel = document.createElement("select");
        sel.className = "studio-select full";
        if (allowEmpty) {
          const noneOpt = document.createElement("option");
          noneOpt.value = "";
          noneOpt.textContent = "— Kein Fallback —";
          if (!currentVal) noneOpt.selected = true;
          sel.appendChild(noneOpt);
        }
        for (const m of matching) {
          const o = document.createElement("option");
          o.value = m.id;
          const prefix = m.location === "local" ? "[LOKAL]" : "[CLOUD]";
          const warn = isBlockedNow(m) ? " (GESPERRT)" : !m.enabled ? " (INAKTIV)" : "";
          o.textContent = `${prefix} ${m.label} — ${m.model_name}${warn}`;
          if (m.id === currentVal) o.selected = true;
          sel.appendChild(o);
        }
        sel.addEventListener("change", () => {
          onChange(sel.value);
          markDirty();
        });
        wrap.appendChild(sel);
        return wrap;
      };

      card.appendChild(
        mkSelect("Primär-Modell (Standard)", slot.primary_id, false, (v) => {
          slot.primary_id = v;
        }),
      );
      card.appendChild(
        mkSelect("Automatisches Fallback (bei Offline / Fehler)", slot.fallback_id, true, (v) => {
          slot.fallback_id = v;
        }),
      );

      grid.appendChild(card);
    }

    contentEl.appendChild(grid);
  }

  // --------------------------------------------------------------------------
  // SECTION 3: HARDWARE, GPU & PERFORMANCE
  // --------------------------------------------------------------------------
  function renderHardwareSection() {
    const hw = hardware!;
    const grid = document.createElement("div");
    grid.className = "admin-cards-grid";

    // Card 1: Live Hardware Telemetry
    const cSys = document.createElement("div");
    cSys.className = "admin-card";
    cSys.innerHTML = `
      <div class="admin-card-title">Erkannte System-Hardware (Live)</div>
      <div class="admin-card-desc">Diese Werte wurden beim Start direkt von wgpu und FFmpeg auf deinem Rechner ausgelesen.</div>
      <div class="kv-grid">
        <span class="k">Grafikkarte (GPU)</span><span class="v mono">${escapeHtml(systemInfo?.gpu_name ?? "--")}</span>
        <span class="k">GPU-Backend</span><span class="v mono">${escapeHtml(systemInfo?.gpu_backend ?? "--")}</span>
        <span class="k">Aktive Encoder</span><span class="v mono">${escapeHtml(systemInfo?.detected_encoders ?? "--")}</span>
        <span class="k">Aktives Projekt</span><span class="v">${escapeHtml(systemInfo?.active_project ?? "--")} (REV ${systemInfo?.revision_id ?? 0})</span>
      </div>
    `;
    grid.appendChild(cSys);

    // Card 2: Memory & VRAM Guardrails
    const cMem = document.createElement("div");
    cMem.className = "admin-card";
    cMem.innerHTML = `
      <div class="admin-card-title">VRAM- &amp; RAM-Schutzgrenzen</div>
      <div class="admin-card-desc">Verhindert Grafikspeicher-Überlauf bei paralleler GPU-Vorschau und lokalen KI-Modellen (empfohlen für 6 GB VRAM / 16 GB RAM).</div>
    `;
    cMem.appendChild(
      mkRangeField("VRAM-Budget (MB)", hw.vram_budget_mb, 1024, 5500, 100, " MB", (v) => {
        hw.vram_budget_mb = v;
        markDirty();
      }),
    );
    cMem.appendChild(
      mkRangeField("Max. parallele Video-Decoder (LRU-Pool)", hw.decoder_pool_size, 1, 8, 1, " Decoder", (v) => {
        hw.decoder_pool_size = v;
        markDirty();
      }),
    );
    grid.appendChild(cMem);

    // Card 3: Preview & Export Defaults
    const cPerf = document.createElement("div");
    cPerf.className = "admin-card";
    cPerf.innerHTML = `
      <div class="admin-card-title">Vorschau- &amp; Export-Performance</div>
      <div class="admin-card-desc">Bestimmt die Geschwindigkeit beim Timeline-Scrubbing und die Standardwerte auf der Deliver-Page.</div>
    `;

    const scrubWrap = document.createElement("div");
    scrubWrap.className = "adm-field";
    scrubWrap.innerHTML = `<label>Vorschau-Breite beim Scrubbing / Abspielen</label>`;
    const scrubSel = document.createElement("select");
    scrubSel.className = "studio-select full";
    for (const [val, lbl] of [
      [720, "720 px — Ultra-Schnell (minimale Latenz)"],
      [960, "960 px — Empfohlen (schnell + gestochen scharf bei Pause)"],
      [1920, "1920 px — Immer volle 1080p-Auflösung"],
    ] as Array<[number, string]>) {
      const o = document.createElement("option");
      o.value = String(val);
      o.textContent = lbl;
      if (hw.scrub_preview_width === val) o.selected = true;
      scrubSel.appendChild(o);
    }
    scrubSel.addEventListener("change", () => {
      hw.scrub_preview_width = Number(scrubSel.value);
      markDirty();
    });
    scrubWrap.appendChild(scrubSel);
    cPerf.appendChild(scrubWrap);

    cPerf.appendChild(
      mkRangeField("Standard Video-Export-Bitrate", hw.default_video_bitrate_mbps, 2, 30, 1, " Mbps", (v) => {
        hw.default_video_bitrate_mbps = v;
        markDirty();
      }),
    );

    const audWrap = document.createElement("div");
    audWrap.className = "adm-field";
    audWrap.innerHTML = `<label>Standard Audio-Export-Bitrate (AAC 48 kHz)</label>`;
    const audSel = document.createElement("select");
    audSel.className = "studio-select full";
    for (const [val, lbl] of [
      [128, "128 kbps — Kompakt"],
      [192, "192 kbps — Broadcast / YouTube Standard"],
      [320, "320 kbps — Master-Qualität"],
    ] as Array<[number, string]>) {
      const o = document.createElement("option");
      o.value = String(val);
      o.textContent = lbl;
      if (hw.default_audio_bitrate_kbps === val) o.selected = true;
      audSel.appendChild(o);
    }
    audSel.addEventListener("change", () => {
      hw.default_audio_bitrate_kbps = Number(audSel.value);
      markDirty();
    });
    audWrap.appendChild(audSel);
    cPerf.appendChild(audWrap);

    const hwChk = document.createElement("label");
    hwChk.className = "big-switch";
    hwChk.innerHTML = `<input type="checkbox" ${hw.prefer_hw_encoder ? "checked" : ""} /> <span>Hardware-Encoder (MediaFoundation / NVENC) bevorzugen</span>`;
    hwChk.querySelector("input")!.addEventListener("change", (e) => {
      hw.prefer_hw_encoder = (e.target as HTMLInputElement).checked;
      markDirty();
    });
    cPerf.appendChild(hwChk);
    grid.appendChild(cPerf);

    contentEl.appendChild(grid);
  }

  // --------------------------------------------------------------------------
  // SECTION 4: VIDEO, AUDIO & BROADCAST STANDARDS
  // --------------------------------------------------------------------------
  function renderBroadcastSection() {
    const bc = broadcast!;
    const grid = document.createElement("div");
    grid.className = "admin-cards-grid";

    // Video Canvas & Color
    const cVid = document.createElement("div");
    cVid.className = "admin-card";
    cVid.innerHTML = `
      <div class="admin-card-title">Video-Format &amp; Farbraum (Neue Projekte)</div>
      <div class="admin-card-desc">AetherCut rendert intern immer in Linear Rec.709 (Rgba16Float) mit getrenntem Grafik-Pfad, damit weiße Folien exakt #FFFFFF bleiben.</div>
    `;
    cVid.appendChild(
      mkSelectField(
        "Standard-Auflösung",
        bc.default_resolution,
        [
          ["1920x1080", "1920×1080 — Full HD 16:9 (Standard)"],
          ["3840x2160", "3840×2160 — 4K UHD 16:9"],
          ["1080x1920", "1080×1920 — Hochformat 9:16 (Shorts / Reels)"],
          ["1280x720", "1280×720 — HD 720p"],
        ],
        (v) => {
          bc.default_resolution = v;
          markDirty();
        },
      ),
    );
    cVid.appendChild(
      mkSelectField(
        "Standard-Bildrate (FPS)",
        String(bc.default_fps),
        [
          ["24", "24 fps — Kino"],
          ["25", "25 fps — Europa / PAL Broadcast"],
          ["30", "30 fps — Web / YouTube / Screencasts (Empfohlen)"],
          ["50", "50 fps — PAL Smooth"],
          ["60", "60 fps — High Frame Rate"],
        ],
        (v) => {
          bc.default_fps = Number(v);
          markDirty();
        },
      ),
    );
    cVid.appendChild(
      mkSelectField(
        "Ausgabe-Farbraum",
        bc.output_colorspace,
        [
          ["rec709", "Rec.709 (1-1-1 TV-Range — Broadcast & YouTube Standard)"],
          ["srgb", "sRGB (Web / Browser)"],
          ["rec2020_pq", "Rec.2020 PQ (HDR10)"],
        ],
        (v) => {
          bc.output_colorspace = v;
          markDirty();
        },
      ),
    );
    grid.appendChild(cVid);

    // Broadcast Audio Mastering
    const cAud = document.createElement("div");
    cAud.className = "admin-card";
    cAud.innerHTML = `
      <div class="admin-card-title">Broadcast-Audio &amp; EBU R128 Lautheit</div>
      <div class="admin-card-desc">Automatische Lautheits-Normalisierung und Musik-Ducking beim Mastering.</div>
    `;
    cAud.appendChild(
      mkSelectField(
        "Ziel-Lautheit (LUFS)",
        String(bc.target_lufs),
        [
          ["-14", "-14.0 LUFS — YouTube / Spotify (Lauter)"],
          ["-16", "-16.0 LUFS — Web / Online-Kurse / Podcasts (Empfohlen)"],
          ["-23", "-23.0 LUFS — EBU R128 TV-Rundfunk (ARD/ZDF/ORF)"],
        ],
        (v) => {
          bc.target_lufs = Number(v);
          markDirty();
        },
      ),
    );
    cAud.appendChild(
      mkRangeField("True-Peak Brickwall-Limit", bc.true_peak_dbtp, -3.0, -0.5, 0.1, " dBTP", (v) => {
        bc.true_peak_dbtp = v;
        markDirty();
      }),
    );
    cAud.appendChild(
      mkRangeField("Musik Auto-Ducking bei Sprache", bc.auto_duck_db, -24, -4, 1, " dB", (v) => {
        bc.auto_duck_db = v;
        markDirty();
      }),
    );
    grid.appendChild(cAud);

    // Language & Subtitles QC
    const cSub = document.createElement("div");
    cSub.className = "admin-card";
    cSub.innerHTML = `
      <div class="admin-card-title">Sprache, Untertitel &amp; Stille-Schnitt (QC)</div>
      <div class="admin-card-desc">Grenzwerte für automatische Transkription, Stille-Entfernung und den Video-Linter.</div>
    `;
    cSub.appendChild(
      mkSelectField(
        "Standard-Projektsprache",
        bc.default_language,
        [
          ["de", "Deutsch (de)"],
          ["en", "Englisch (en)"],
          ["fr", "Französisch (fr)"],
          ["es", "Spanisch (es)"],
          ["it", "Italienisch (it)"],
        ],
        (v) => {
          bc.default_language = v;
          markDirty();
        },
      ),
    );
    cSub.appendChild(
      mkRangeField("Max. Untertitel-Tempo (QC-Warnung)", bc.max_subtitle_cps, 14, 30, 1, " Z/s", (v) => {
        bc.max_subtitle_cps = v;
        markDirty();
      }),
    );
    cSub.appendChild(
      mkRangeField("Stille-Erkennung Mindestdauer", bc.silence_min_ms, 200, 1500, 50, " ms", (v) => {
        bc.silence_min_ms = v;
        markDirty();
      }),
    );
    grid.appendChild(cSub);

    contentEl.appendChild(grid);
  }

  // --------------------------------------------------------------------------
  // SECTION 5: SICHERHEIT, LIZENZEN & PFADE
  // --------------------------------------------------------------------------
  function renderSecuritySection() {
    const sec = security!;

    const mkToggleCard = (
      title: string,
      desc: string,
      checked: boolean,
      activeCls: string,
      onChange: (val: boolean) => void,
    ) => {
      const card = document.createElement("div");
      card.className = `toggle-card ${checked ? activeCls : ""}`;
      card.innerHTML = `
        <div>
          <div class="admin-card-title">${title}</div>
          <div class="admin-card-desc">${desc}</div>
        </div>
        <label class="big-switch">
          <input type="checkbox" ${checked ? "checked" : ""} />
          <span>${checked ? "AKTIV" : "AUS"}</span>
        </label>
      `;
      const inp = card.querySelector<HTMLInputElement>("input")!;
      inp.addEventListener("change", () => {
        onChange(inp.checked);
        markDirty();
        renderCurrentSection();
      });
      return card;
    };

    contentEl.appendChild(
      mkToggleCard(
        "Kommerzielle Lizenz-Prüfung (--strict-commercial-licenses)",
        "Blockiert automatisch alle Non-Commercial- oder GPL-Modelle (z. B. CrisperWhisper), damit kommerzielle Kundenprojekte rechtlich sauber bleiben.",
        sec.strict_commercial_licenses,
        "active-guard",
        (v) => (sec.strict_commercial_licenses = v),
      ),
    );

    contentEl.appendChild(
      mkToggleCard(
        "DSGVO-Offline-Modus: Nur lokale KI erlauben",
        "Sperrt sämtliche Cloud-KI-Aufrufe (Gemini, OpenAI, Anthropic, Deepgram, ElevenLabs) sofort. Ideal für vertrauliche Aufnahmen oder Offline-Betrieb.",
        sec.offline_local_only,
        "active-offline",
        (v) => (sec.offline_local_only = v),
      ),
    );

    contentEl.appendChild(
      mkToggleCard(
        "PII-Human-Signoff vor Export erzwingen",
        "Wenn der PII-Scanner E-Mails, Passwörter oder API-Keys im Videobild findet, blockiert der QC-Linter den finalen Export bis zur manuellen Freigabe.",
        sec.require_pii_human_signoff,
        "active-guard",
        (v) => (sec.require_pii_human_signoff = v),
      ),
    );

    const pathsCard = document.createElement("div");
    pathsCard.className = "admin-card";
    pathsCard.innerHTML = `
      <div class="admin-card-title">Lokale Arbeitsordner &amp; Konfigurationsdatei</div>
      <div class="admin-card-desc">Gespeichert in <code class="mono">${escapeHtml(configPath)}</code> (über <code>.gitignore</code> vor Git-Commits geschützt).</div>
    `;
    const pg = document.createElement("div");
    pg.className = "adm-form-grid";
    pg.appendChild(
      mkTextField("Lokaler KI-Modell-Ordner", sec.models_dir, (v) => {
        sec.models_dir = v;
        markDirty();
      }),
    );
    pg.appendChild(
      mkTextField("Standard Export-Ordner (relativ zum Projekt)", sec.exports_dir, (v) => {
        sec.exports_dir = v;
        markDirty();
      }),
    );
    pg.appendChild(
      mkTextField("Medien-Upload-Ordner (relativ zum Projekt)", sec.uploads_dir, (v) => {
        sec.uploads_dir = v;
        markDirty();
      }),
    );
    pathsCard.appendChild(pg);
    contentEl.appendChild(pathsCard);
  }

  // Reusable clean form field builders
  function mkTextField(
    label: string,
    value: string,
    onChange: (v: string) => void,
    hint?: string,
  ): HTMLElement {
    const f = document.createElement("div");
    f.className = "adm-field";
    const lbl = document.createElement("label");
    lbl.textContent = label;
    const inp = document.createElement("input");
    inp.type = "text";
    inp.className = "studio-text-input";
    inp.value = value;
    inp.addEventListener("input", () => onChange(inp.value));
    f.appendChild(lbl);
    f.appendChild(inp);
    if (hint) {
      const h = document.createElement("div");
      h.className = "field-hint";
      h.textContent = hint;
      f.appendChild(h);
    }
    return f;
  }

  function mkNumField(
    label: string,
    value: number,
    min: number,
    max: number,
    step: number,
    onChange: (v: number) => void,
  ): HTMLElement {
    const f = document.createElement("div");
    f.className = "adm-field";
    const lbl = document.createElement("label");
    lbl.textContent = label;
    const inp = document.createElement("input");
    inp.type = "number";
    inp.className = "studio-num";
    inp.min = String(min);
    inp.max = String(max);
    inp.step = String(step);
    inp.value = String(value);
    inp.addEventListener("change", () => onChange(Number(inp.value) || 0));
    f.appendChild(lbl);
    f.appendChild(inp);
    return f;
  }

  function mkRangeField(
    label: string,
    value: number,
    min: number,
    max: number,
    step: number,
    suffix: string,
    onChange: (v: number) => void,
  ): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "r-slider-row";
    const head = document.createElement("div");
    head.className = "r-slider-head";
    const lbl = document.createElement("span");
    lbl.textContent = label;
    const valSpan = document.createElement("span");
    valSpan.className = "num-val";
    valSpan.textContent = `${value}${suffix}`;
    head.appendChild(lbl);
    head.appendChild(valSpan);

    const sl = document.createElement("input");
    sl.type = "range";
    sl.className = "r-range";
    sl.min = String(min);
    sl.max = String(max);
    sl.step = String(step);
    sl.value = String(value);
    sl.addEventListener("input", () => {
      const n = Number(sl.value);
      valSpan.textContent = `${n}${suffix}`;
      onChange(n);
    });
    wrap.appendChild(head);
    wrap.appendChild(sl);
    return wrap;
  }

  function mkSelectField(
    label: string,
    value: string,
    options: Array<[string, string]>,
    onChange: (v: string) => void,
  ): HTMLElement {
    const f = document.createElement("div");
    f.className = "adm-field";
    const lbl = document.createElement("label");
    lbl.textContent = label;
    const sel = document.createElement("select");
    sel.className = "studio-select full";
    for (const [val, txt] of options) {
      const o = document.createElement("option");
      o.value = val;
      o.textContent = txt;
      if (val === value) o.selected = true;
      sel.appendChild(o);
    }
    sel.addEventListener("change", () => onChange(sel.value));
    f.appendChild(lbl);
    f.appendChild(sel);
    return f;
  }

  function escapeHtml(s: string): string {
    return s
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  // Navigation bindings
  document.querySelectorAll<HTMLButtonElement>("[data-admin-sec]").forEach((b) => {
    b.addEventListener("click", () => {
      activeSection = b.dataset.adminSec as AdminSection;
      renderCurrentSection();
    });
  });

  btnAdminSave.addEventListener("click", () => void saveConfig());
  btnAdminReset.addEventListener("click", () => void resetConfig());
  btnAdminExportJson.addEventListener("click", exportSafeJson);
  btnAdminClose.addEventListener("click", () => {
    close();
    hooks.onClose();
  });

  async function open(section?: AdminSection) {
    if (section) activeSection = section;
    visible = true;
    studioBody.classList.add("hidden");
    adminWorkspace.classList.remove("hidden");
    btnOpenAdmin.classList.add("active");
    if (!routing || !dirty) {
      await loadConfig();
    } else {
      renderCurrentSection();
    }
    await pollDownloadsOnce();
  }

  function close() {
    stopDownloadPoll();
    visible = false;
    adminWorkspace.classList.add("hidden");
    studioBody.classList.remove("hidden");
    btnOpenAdmin.classList.remove("active");
  }

  btnOpenAdmin.addEventListener("click", () => {
    if (visible) {
      close();
      hooks.onClose();
    } else {
      void open();
    }
  });

  return {
    load: loadConfig,
    open,
    close,
    isOpen: () => visible,
  };
}
