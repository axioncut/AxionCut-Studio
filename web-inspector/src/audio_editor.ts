/**
 * AxionCut Studio — Essentieller Audio-Editor (Studio Clip DSP & Wellenform-Editor)
 *
 * Features:
 *   - Interaktiver Stereo-Wellenform-Canvas mit:
 *       * Ziehbaren Fade-In / Fade-Out Handles (Equal-Power)
 *       * Interaktiver Volume/Gain-Automation-Kurve (Doppelklick = Knoten, Ziehen = dB, Rechtsklick = Löschen)
 *       * Stille-Region-Markierungen + 1-Klick Auto-Silence-Cut
 *       * Live-Playhead-Linie inkl. Direkt-Scrubbing
 *   - 3-Band Parametric EQ + High-Pass Filter mit Echtzeit-Biquad-Frequenzgang-Graph (20 Hz – 20 kHz)
 *   - Dynamics & Cleanup: Soft-Knee Kompressor, Noise Gate / CPU-Denoise, 6.5 kHz De-Esser
 *   - 1-Klick Audio-Presets (Flat, Broadcast Voice, Warm Podcast, Crisp, Music Bed, Telephone)
 *   - Gain, Constant-Power Stereo-Pan, J-Cut / L-Cut (ms), Clip-Normalisierung (LUFS / Peak), Split @ Playhead
 *   - Live Sidechain Auto-Ducking für den Music-Bus (sofort hörbar + im MP4-Export aktiv)
 */

import {
  TICKS_PER_MS,
  TICKS_PER_SEC,
  evaluateScalarKeyframes,
  extractChannelData,
  type KfClipLike,
  type ScalarKeyframe,
} from "./keyframes";

export interface ClipAudioDsp {
  hpf_hz: number;
  eq_low_db: number;
  eq_mid_hz: number;
  eq_mid_db: number;
  eq_high_db: number;
  comp_enabled: boolean;
  comp_threshold_db: number;
  comp_ratio: number;
  denoise_enabled: boolean;
  noise_gate_db: number;
  deesser_strength: number;
}

export interface FullAudioClipLike extends KfClipLike {
  asset_id: string;
  audio?: {
    bus: string;
    muted: boolean;
    gain_db: unknown;
    pan?: number;
    audio_in_offset_ticks?: number;
    audio_out_offset_ticks?: number;
    fade_in_ticks: number;
    fade_out_ticks: number;
    dsp?: Partial<ClipAudioDsp>;
  } | null;
}

export interface AudioEditorCallbacks {
  fetchJson: <T>(url: string, init?: RequestInit) => Promise<T>;
  refreshState: () => Promise<void>;
  refreshAudioMix: () => Promise<void>;
  refreshAudioMixer: () => Promise<void>;
  getPlayheadTick: () => number;
  seekPlayhead: (tick: number) => void;
  togglePlay: () => void;
  isPlaying: () => boolean;
  formatTc: (tick: number) => string;
  doUndo: () => Promise<void>;
  openGainKeyframes: () => void;
  setStatusHint: (msg: string) => void;
}

export interface AudioEditorController {
  open: (preferredClipId?: string | null) => void;
  close: () => void;
  isOpen: () => boolean;
  syncClips: (
    allClips: Array<{ clip: FullAudioClipLike; label: string }>,
    selectedClipId: string | null,
    musicDucking?: { enabled: boolean; source_bus: string; depth_db: number; lookahead_ms: number } | null,
  ) => void;
  updatePlayhead: (globalTick: number) => void;
  syncPlayState: (playing: boolean) => void;
  refreshActiveAnalysis: () => Promise<void>;
}

interface SilenceRegion {
  start_ticks: number;
  end_ticks: number;
  start_ms: number;
  end_ms: number;
  duration_ms: number;
  avg_dbfs: number;
}

interface ClipAnalyzeResp {
  clip_id: string;
  duration_ticks: number;
  duration_sec: number;
  frames: number;
  peak_dbfs: number;
  rms_dbfs: number;
  integrated_lufs: number;
  true_peak_dbtp: number;
  peaks_l: number[];
  peaks_r: number[];
  silences: SilenceRegion[];
}

function defaultDsp(): ClipAudioDsp {
  return {
    hpf_hz: 0,
    eq_low_db: 0,
    eq_mid_hz: 1200,
    eq_mid_db: 0,
    eq_high_db: 0,
    comp_enabled: false,
    comp_threshold_db: -18,
    comp_ratio: 3.0,
    denoise_enabled: false,
    noise_gate_db: -44,
    deesser_strength: 0,
  };
}

const DSP_PRESETS: Array<{ id: string; label: string; dsp: ClipAudioDsp }> = [
  { id: "flat", label: "Flat", dsp: defaultDsp() },
  {
    id: "broadcast_voice",
    label: "Broadcast Voice",
    dsp: {
      hpf_hz: 85,
      eq_low_db: -1.5,
      eq_mid_hz: 3200,
      eq_mid_db: 2.5,
      eq_high_db: 1.5,
      comp_enabled: true,
      comp_threshold_db: -18,
      comp_ratio: 3.2,
      denoise_enabled: true,
      noise_gate_db: -44,
      deesser_strength: 0.45,
    },
  },
  {
    id: "warm_podcast",
    label: "Warm Podcast",
    dsp: {
      hpf_hz: 70,
      eq_low_db: 2.5,
      eq_mid_hz: 2400,
      eq_mid_db: 1.8,
      eq_high_db: 1.0,
      comp_enabled: true,
      comp_threshold_db: -20,
      comp_ratio: 3.5,
      denoise_enabled: true,
      noise_gate_db: -46,
      deesser_strength: 0.35,
    },
  },
  {
    id: "crisp_clarity",
    label: "Crisp Clarity",
    dsp: {
      hpf_hz: 110,
      eq_low_db: -3.0,
      eq_mid_hz: 3800,
      eq_mid_db: 4.0,
      eq_high_db: 3.0,
      comp_enabled: true,
      comp_threshold_db: -16,
      comp_ratio: 2.8,
      denoise_enabled: false,
      noise_gate_db: -44,
      deesser_strength: 0.55,
    },
  },
  {
    id: "music_bed",
    label: "Music Bed",
    dsp: {
      hpf_hz: 45,
      eq_low_db: -1.0,
      eq_mid_hz: 1800,
      eq_mid_db: -4.0,
      eq_high_db: -1.5,
      comp_enabled: true,
      comp_threshold_db: -14,
      comp_ratio: 2.0,
      denoise_enabled: false,
      noise_gate_db: -50,
      deesser_strength: 0,
    },
  },
  {
    id: "telephone",
    label: "Telephone FX",
    dsp: {
      hpf_hz: 320,
      eq_low_db: -10.0,
      eq_mid_hz: 1400,
      eq_mid_db: 7.0,
      eq_high_db: -11.0,
      comp_enabled: true,
      comp_threshold_db: -24,
      comp_ratio: 6.0,
      denoise_enabled: false,
      noise_gate_db: -50,
      deesser_strength: 0,
    },
  },
];

// =========================================================================
// BIQUAD MAGNITUDE RESPONSE (matches axioncut-audio/src/broadcast.rs 1:1)
// =========================================================================

interface BiquadCoeff {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

function normBiquad(b0: number, b1: number, b2: number, a0: number, a1: number, a2: number): BiquadCoeff {
  return { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
}

function bqHighPass(sr: number, freq: number, q: number): BiquadCoeff {
  const w0 = (2 * Math.PI * freq) / sr;
  const c = Math.cos(w0);
  const alpha = Math.sin(w0) / (2 * q);
  return normBiquad((1 + c) * 0.5, -(1 + c), (1 + c) * 0.5, 1 + alpha, -2 * c, 1 - alpha);
}

function bqPeaking(sr: number, freq: number, q: number, gainDb: number): BiquadCoeff {
  const a = Math.pow(10, gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sr;
  const c = Math.cos(w0);
  const alpha = Math.sin(w0) / (2 * q);
  return normBiquad(1 + alpha * a, -2 * c, 1 - alpha * a, 1 + alpha / a, -2 * c, 1 - alpha / a);
}

function bqLowShelf(sr: number, freq: number, slope: number, gainDb: number): BiquadCoeff {
  const a = Math.pow(10, gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sr;
  const c = Math.cos(w0);
  const s = Math.sin(w0);
  const alpha = s * 0.5 * Math.sqrt(Math.max(0, (a + 1 / a) * (1 / slope - 1) + 2));
  const twoSqrt = 2 * Math.sqrt(a) * alpha;
  return normBiquad(
    a * (a + 1 - (a - 1) * c + twoSqrt),
    2 * a * (a - 1 - (a + 1) * c),
    a * (a + 1 - (a - 1) * c - twoSqrt),
    a + 1 + (a - 1) * c + twoSqrt,
    -2 * (a - 1 + (a + 1) * c),
    a + 1 + (a - 1) * c - twoSqrt,
  );
}

function bqHighShelf(sr: number, freq: number, slope: number, gainDb: number): BiquadCoeff {
  const a = Math.pow(10, gainDb / 40);
  const w0 = (2 * Math.PI * freq) / sr;
  const c = Math.cos(w0);
  const s = Math.sin(w0);
  const alpha = s * 0.5 * Math.sqrt(Math.max(0, (a + 1 / a) * (1 / slope - 1) + 2));
  const twoSqrt = 2 * Math.sqrt(a) * alpha;
  return normBiquad(
    a * (a + 1 + (a - 1) * c + twoSqrt),
    -2 * a * (a - 1 + (a + 1) * c),
    a * (a + 1 + (a - 1) * c - twoSqrt),
    a + 1 - (a - 1) * c + twoSqrt,
    2 * (a - 1 - (a + 1) * c),
    a + 1 - (a - 1) * c - twoSqrt,
  );
}

function biquadMagDb(bq: BiquadCoeff, freq: number, sr: number): number {
  const w = (2 * Math.PI * freq) / sr;
  const cw = Math.cos(w);
  const sw = Math.sin(w);
  const c2w = Math.cos(2 * w);
  const s2w = Math.sin(2 * w);
  const nr = bq.b0 + bq.b1 * cw + bq.b2 * c2w;
  const ni = -(bq.b1 * sw + bq.b2 * s2w);
  const dr = 1 + bq.a1 * cw + bq.a2 * c2w;
  const di = -(bq.a1 * sw + bq.a2 * s2w);
  const magSq = (nr * nr + ni * ni) / Math.max(1e-12, dr * dr + di * di);
  return 10 * Math.log10(Math.max(1e-12, magSq));
}

// =========================================================================
// AUDIO EDITOR CONTROLLER
// =========================================================================

export function initAudioEditor(cb: AudioEditorCallbacks): AudioEditorController {
  const modalBackdrop = document.getElementById("audio-editor-modal") as HTMLElement;
  const popupWindow = document.getElementById("ae-popup-window") as HTMLElement;
  const titlebar = document.getElementById("ae-popup-titlebar") as HTMLElement;
  const btnClose = document.getElementById("btn-ae-close") as HTMLButtonElement;
  const btnPlay = document.getElementById("btn-ae-play") as HTMLButtonElement;
  const btnUndo = document.getElementById("btn-ae-undo") as HTMLButtonElement;
  const tcReadout = document.getElementById("ae-tc-readout") as HTMLElement;
  const slWfZoom = document.getElementById("sl-ae-wf-zoom") as HTMLInputElement;
  const valWfZoom = document.getElementById("val-ae-wf-zoom") as HTMLElement;
  const wfScroll = document.getElementById("ae-wf-scroll") as HTMLElement;
  const selClipBus = document.getElementById("ae-clip-bus") as HTMLSelectElement;
  const chkClipMute = document.getElementById("chk-ae-mute") as HTMLInputElement;

  const clipSelect = document.getElementById("ae-clip-select") as HTMLSelectElement;
  const wfCanvas = document.getElementById("ae-waveform-canvas") as HTMLCanvasElement;
  const wfCtx = wfCanvas.getContext("2d")!;
  const eqCanvas = document.getElementById("ae-eq-canvas") as HTMLCanvasElement;
  const eqCtx = eqCanvas.getContext("2d")!;

  const mPeakEl = document.getElementById("ae-m-peak") as HTMLElement;
  const mRmsEl = document.getElementById("ae-m-rms") as HTMLElement;
  const mLufsEl = document.getElementById("ae-m-lufs") as HTMLElement;
  const mSilEl = document.getElementById("ae-m-silences") as HTMLElement;
  const aeStatusEl = document.getElementById("ae-status") as HTMLElement;

  const btnNormLufs = document.getElementById("btn-ae-norm-lufs") as HTMLButtonElement;
  const btnNormPeak = document.getElementById("btn-ae-norm-peak") as HTMLButtonElement;
  const btnSplit = document.getElementById("btn-ae-split") as HTMLButtonElement;
  const btnOpenKf = document.getElementById("btn-ae-gain-kf") as HTMLButtonElement;
  const btnDetectSil = document.getElementById("btn-ae-detect-sil") as HTMLButtonElement;
  const btnCutSil = document.getElementById("btn-ae-cut-sil") as HTMLButtonElement;
  const slSilThresh = document.getElementById("sl-ae-sil-thresh") as HTMLInputElement;
  const valSilThresh = document.getElementById("val-ae-sil-thresh") as HTMLElement;

  const slGain = document.getElementById("sl-ae-gain") as HTMLInputElement;
  const valGain = document.getElementById("val-ae-gain") as HTMLElement;
  const slPan = document.getElementById("sl-ae-pan") as HTMLInputElement;
  const valPan = document.getElementById("val-ae-pan") as HTMLElement;
  const inFadeIn = document.getElementById("in-ae-fade-in") as HTMLInputElement;
  const inFadeOut = document.getElementById("in-ae-fade-out") as HTMLInputElement;
  const inJCut = document.getElementById("in-ae-jcut") as HTMLInputElement;
  const inLCut = document.getElementById("in-ae-lcut") as HTMLInputElement;

  const presetStrip = document.getElementById("ae-dsp-presets") as HTMLElement;
  const slHpf = document.getElementById("sl-ae-hpf") as HTMLInputElement;
  const valHpf = document.getElementById("val-ae-hpf") as HTMLElement;
  const slEqLow = document.getElementById("sl-ae-eq-low") as HTMLInputElement;
  const valEqLow = document.getElementById("val-ae-eq-low") as HTMLElement;
  const slEqMid = document.getElementById("sl-ae-eq-mid") as HTMLInputElement;
  const valEqMid = document.getElementById("val-ae-eq-mid") as HTMLElement;
  const slEqMidHz = document.getElementById("sl-ae-eq-mid-hz") as HTMLInputElement;
  const valEqMidHz = document.getElementById("val-ae-eq-mid-hz") as HTMLElement;
  const slEqHigh = document.getElementById("sl-ae-eq-high") as HTMLInputElement;
  const valEqHigh = document.getElementById("val-ae-eq-high") as HTMLElement;

  const chkComp = document.getElementById("chk-ae-comp") as HTMLInputElement;
  const slCompThresh = document.getElementById("sl-ae-comp-thresh") as HTMLInputElement;
  const valCompThresh = document.getElementById("val-ae-comp-thresh") as HTMLElement;
  const slCompRatio = document.getElementById("sl-ae-comp-ratio") as HTMLInputElement;
  const valCompRatio = document.getElementById("val-ae-comp-ratio") as HTMLElement;

  const chkDenoise = document.getElementById("chk-ae-denoise") as HTMLInputElement;
  const slGate = document.getElementById("sl-ae-gate") as HTMLInputElement;
  const valGate = document.getElementById("val-ae-gate") as HTMLElement;
  const slDeess = document.getElementById("sl-ae-deess") as HTMLInputElement;
  const valDeess = document.getElementById("val-ae-deess") as HTMLElement;

  // Live Sidechain Auto-Ducking controls (Music Bus)
  const chkDuck = document.getElementById("chk-fl-duck") as HTMLInputElement;
  const slDuckDepth = document.getElementById("sl-fl-duck-depth") as HTMLInputElement;
  const valDuckDepth = document.getElementById("val-fl-duck-depth") as HTMLElement;
  const slDuckLook = document.getElementById("sl-fl-duck-look") as HTMLInputElement;
  const valDuckLook = document.getElementById("val-fl-duck-look") as HTMLElement;

  let clipsList: Array<{ clip: FullAudioClipLike; label: string }> = [];
  let activeClip: FullAudioClipLike | null = null;
  let analysis: ClipAnalyzeResp | null = null;
  let globalPlayheadTick = 0;

  let curDsp: ClipAudioDsp = defaultDsp();
  let curFadeInMs = 5;
  let curFadeOutMs = 5;
  let curGainKfs: ScalarKeyframe[] = [];
  let curGainStatic = 0;

  type WfDrag =
    | null
    | { kind: "fade_in" }
    | { kind: "fade_out" }
    | { kind: "env_kf"; idx: number }
    | { kind: "playhead" };
  let wfDrag: WfDrag = null;
  let selectedEnvIdx = -1;

  function setStatus(msg: string) {
    aeStatusEl.textContent = msg;
  }

  function formatPan(p: number): string {
    if (Math.abs(p) < 0.03) return "C";
    return p < 0 ? `L${Math.round(-p * 100)}` : `R${Math.round(p * 100)}`;
  }

  function syncControlsFromClip(clip: FullAudioClipLike | null) {
    activeClip = clip;
    const disabled = !clip;
    [
      btnNormLufs,
      btnNormPeak,
      btnSplit,
      btnOpenKf,
      btnDetectSil,
      btnCutSil,
      selClipBus,
      chkClipMute,
      slGain,
      slPan,
      inFadeIn,
      inFadeOut,
      inJCut,
      inLCut,
      slHpf,
      slEqLow,
      slEqMid,
      slEqMidHz,
      slEqHigh,
      chkComp,
      slCompThresh,
      slCompRatio,
      chkDenoise,
      slGate,
      slDeess,
    ].forEach((el) => {
      el.disabled = disabled;
    });

    if (!clip) {
      analysis = null;
      curGainKfs = [];
      curGainStatic = 0;
      curDsp = defaultDsp();
      mPeakEl.textContent = "--";
      mRmsEl.textContent = "--";
      mLufsEl.textContent = "--";
      mSilEl.textContent = "0";
      drawWaveform();
      drawEqCurve();
      return;
    }

    const aud = clip.audio;
    selClipBus.value = aud?.bus ?? "voice";
    chkClipMute.checked = Boolean(aud?.muted);
    const gData = extractChannelData(clip, "gain_db");
    curGainKfs = gData.keyframes.map((k) => ({ ...k, interpolation: { ...k.interpolation } }));
    curGainStatic = gData.staticValue;

    const evalGain = evaluateScalarKeyframes(curGainKfs, curGainStatic, 0);
    slGain.value = evalGain.toFixed(1);
    valGain.textContent = gData.keyframed ? `${evalGain >= 0 ? "+" : ""}${evalGain.toFixed(1)} dB (KF)` : `${evalGain >= 0 ? "+" : ""}${evalGain.toFixed(1)} dB`;

    const pan = aud?.pan ?? 0;
    slPan.value = pan.toFixed(2);
    valPan.textContent = formatPan(pan);

    curFadeInMs = Math.round((aud?.fade_in_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS);
    curFadeOutMs = Math.round((aud?.fade_out_ticks ?? 5 * TICKS_PER_MS) / TICKS_PER_MS);
    inFadeIn.value = String(curFadeInMs);
    inFadeOut.value = String(curFadeOutMs);
    inJCut.value = String(Math.max(0, Math.round(-(aud?.audio_in_offset_ticks ?? 0) / TICKS_PER_MS)));
    inLCut.value = String(Math.max(0, Math.round((aud?.audio_out_offset_ticks ?? 0) / TICKS_PER_MS)));

    curDsp = { ...defaultDsp(), ...(aud?.dsp ?? {}) };
    syncDspSliders();
    drawEqCurve();
    drawWaveform();
  }

  function syncDspSliders() {
    slHpf.value = String(Math.round(curDsp.hpf_hz));
    valHpf.textContent = curDsp.hpf_hz < 20 ? "Aus" : `${Math.round(curDsp.hpf_hz)} Hz`;
    slEqLow.value = curDsp.eq_low_db.toFixed(1);
    valEqLow.textContent = `${curDsp.eq_low_db >= 0 ? "+" : ""}${curDsp.eq_low_db.toFixed(1)} dB`;
    slEqMid.value = curDsp.eq_mid_db.toFixed(1);
    valEqMid.textContent = `${curDsp.eq_mid_db >= 0 ? "+" : ""}${curDsp.eq_mid_db.toFixed(1)} dB`;
    slEqMidHz.value = String(Math.round(curDsp.eq_mid_hz));
    valEqMidHz.textContent = `${Math.round(curDsp.eq_mid_hz)} Hz`;
    slEqHigh.value = curDsp.eq_high_db.toFixed(1);
    valEqHigh.textContent = `${curDsp.eq_high_db >= 0 ? "+" : ""}${curDsp.eq_high_db.toFixed(1)} dB`;

    chkComp.checked = curDsp.comp_enabled;
    slCompThresh.value = curDsp.comp_threshold_db.toFixed(0);
    valCompThresh.textContent = `${curDsp.comp_threshold_db.toFixed(0)} dB`;
    slCompRatio.value = curDsp.comp_ratio.toFixed(1);
    valCompRatio.textContent = `${curDsp.comp_ratio.toFixed(1)}:1`;

    chkDenoise.checked = curDsp.denoise_enabled;
    slGate.value = curDsp.noise_gate_db.toFixed(0);
    valGate.textContent = `${curDsp.noise_gate_db.toFixed(0)} dB`;
    slDeess.value = String(Math.round(curDsp.deesser_strength * 100));
    valDeess.textContent = `${Math.round(curDsp.deesser_strength * 100)}%`;
  }

  let analysisSeq = 0;

  async function refreshActiveAnalysis() {
    if (!activeClip) return;
    const reqClipId = activeClip.id;
    const reqSeq = ++analysisSeq;
    const thresh = Number(slSilThresh.value) || -38;
    try {
      const resp = await cb.fetchJson<ClipAnalyzeResp>(
        `/api/audio/clip_analyze?clip_id=${encodeURIComponent(reqClipId)}&bins=240&threshold_db=${thresh}&min_ms=320`,
      );
      if (reqSeq !== analysisSeq || activeClip?.id !== reqClipId) return;
      analysis = resp;
      mPeakEl.textContent = resp.peak_dbfs <= -90 ? "-∞" : `${resp.peak_dbfs.toFixed(1)} dB`;
      mPeakEl.className = `tele-val ${resp.peak_dbfs > -0.3 ? "bad" : "good"}`;
      mRmsEl.textContent = resp.rms_dbfs <= -90 ? "-∞" : `${resp.rms_dbfs.toFixed(1)} dB`;
      mLufsEl.textContent = resp.integrated_lufs <= -65 ? "-∞" : `${resp.integrated_lufs.toFixed(1)}`;
      mSilEl.textContent = String(resp.silences.length);
      btnCutSil.disabled = resp.silences.length === 0;
      drawWaveform();
    } catch {
      if (reqSeq !== analysisSeq || activeClip?.id !== reqClipId) return;
      analysis = null;
      mPeakEl.textContent = "Kein Audio";
      mRmsEl.textContent = "--";
      mLufsEl.textContent = "--";
      mSilEl.textContent = "0";
      drawWaveform();
    }
  }

  // =========================================================================
  // INTERACTIVE STEREO WAVEFORM + FADE HANDLES + GAIN ENVELOPE CANVAS
  // =========================================================================

  const WF_PAD = { left: 6, right: 6, top: 14, bottom: 16 };

  function wfRect() {
    const w = wfCanvas.clientWidth || 320;
    const h = wfCanvas.clientHeight || 126;
    return { w, h, pw: Math.max(40, w - WF_PAD.left - WF_PAD.right), ph: Math.max(30, h - WF_PAD.top - WF_PAD.bottom) };
  }

  function dbToWfY(db: number): number {
    const { ph } = wfRect();
    // Map +12 dB (top) .. -36 dB (bottom)
    const frac = (Math.max(-36, Math.min(12, db)) + 36) / 48;
    return WF_PAD.top + (1 - frac) * ph;
  }

  function wfYToDb(y: number): number {
    const { ph } = wfRect();
    const frac = Math.max(0, Math.min(1, 1 - (y - WF_PAD.top) / ph));
    return Math.round((-36 + frac * 48) * 2) / 2;
  }

  function drawWaveform() {
    const dpr = window.devicePixelRatio || 1;
    const { w, h, pw, ph } = wfRect();
    if (wfCanvas.width !== Math.round(w * dpr) || wfCanvas.height !== Math.round(h * dpr)) {
      wfCanvas.width = Math.round(w * dpr);
      wfCanvas.height = Math.round(h * dpr);
    }
    wfCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

    wfCtx.fillStyle = "#101318";
    wfCtx.fillRect(0, 0, w, h);

    const midY = WF_PAD.top + ph * 0.5;
    // Reference grid lines (0 dB envelope line & center waveform axis)
    wfCtx.strokeStyle = "rgba(255,255,255,0.08)";
    wfCtx.lineWidth = 1;
    wfCtx.beginPath();
    wfCtx.moveTo(WF_PAD.left, midY);
    wfCtx.lineTo(WF_PAD.left + pw, midY);
    wfCtx.stroke();

    const y0db = dbToWfY(0);
    wfCtx.save();
    wfCtx.strokeStyle = "rgba(255,255,255,0.14)";
    wfCtx.setLineDash([3, 3]);
    wfCtx.beginPath();
    wfCtx.moveTo(WF_PAD.left, y0db);
    wfCtx.lineTo(WF_PAD.left + pw, y0db);
    wfCtx.stroke();
    wfCtx.restore();

    if (!activeClip) {
      wfCtx.fillStyle = "#6b7280";
      wfCtx.font = "11px Inter, sans-serif";
      wfCtx.textAlign = "center";
      wfCtx.textBaseline = "middle";
      wfCtx.fillText("Kein Audio-Clip ausgewählt", w / 2, h / 2);
      return;
    }

    const durTicks = Math.max(1, activeClip.duration);
    const durMs = durTicks / TICKS_PER_MS;

    // 1. Silence regions overlay
    if (analysis && analysis.silences.length > 0) {
      wfCtx.fillStyle = "rgba(239, 68, 68, 0.22)";
      for (const s of analysis.silences) {
        const x1 = WF_PAD.left + (s.start_ticks / durTicks) * pw;
        const x2 = WF_PAD.left + (s.end_ticks / durTicks) * pw;
        wfCtx.fillRect(x1, WF_PAD.top, Math.max(2, x2 - x1), ph);
      }
    }

    // 2. Stereo waveform bars (L top, R bottom)
    if (analysis && analysis.peaks_l.length > 0) {
      const n = analysis.peaks_l.length;
      const halfH = ph * 0.46;
      const barW = Math.max(1, pw / n);
      for (let i = 0; i < n; i++) {
        const x = WF_PAD.left + (i / n) * pw;
        const pl = Math.min(1, analysis.peaks_l[i]);
        const pr = Math.min(1, analysis.peaks_r[i] ?? pl);
        const hl = Math.max(1, pl * halfH);
        const hr = Math.max(1, pr * halfH);
        const hot = pl > 0.95 || pr > 0.95;
        wfCtx.fillStyle = hot ? "#ef4444" : "#22c55e";
        wfCtx.fillRect(x, midY - hl, Math.max(1, barW - 0.35), hl);
        wfCtx.fillStyle = hot ? "#f87171" : "#16a34a";
        wfCtx.fillRect(x, midY, Math.max(1, barW - 0.35), hr);
      }
    } else {
      wfCtx.fillStyle = "#6b7280";
      wfCtx.font = "10px Inter, sans-serif";
      wfCtx.textAlign = "center";
      wfCtx.textBaseline = "middle";
      wfCtx.fillText("Keine hörbare Wellenform in diesem Clip", w / 2, midY);
    }

    // 3. Fade-In / Fade-Out visual curves + draggable corner handles
    const fiFrac = Math.min(0.49, Math.max(0, curFadeInMs / Math.max(1, durMs)));
    const foFrac = Math.min(0.49, Math.max(0, curFadeOutMs / Math.max(1, durMs)));
    const fiX = WF_PAD.left + fiFrac * pw;
    const foX = WF_PAD.left + (1 - foFrac) * pw;

    if (fiFrac > 0.002) {
      wfCtx.fillStyle = "rgba(15, 18, 24, 0.56)";
      wfCtx.beginPath();
      wfCtx.moveTo(WF_PAD.left, WF_PAD.top);
      wfCtx.lineTo(fiX, WF_PAD.top);
      wfCtx.quadraticCurveTo(WF_PAD.left + (fiX - WF_PAD.left) * 0.25, WF_PAD.top + ph * 0.35, WF_PAD.left, WF_PAD.top + ph);
      wfCtx.closePath();
      wfCtx.fill();

      wfCtx.strokeStyle = "#f59e0b";
      wfCtx.lineWidth = 1.5;
      wfCtx.beginPath();
      wfCtx.moveTo(WF_PAD.left, WF_PAD.top + ph);
      wfCtx.quadraticCurveTo(WF_PAD.left + (fiX - WF_PAD.left) * 0.25, WF_PAD.top + ph * 0.35, fiX, WF_PAD.top);
      wfCtx.stroke();
    }

    if (foFrac > 0.002) {
      wfCtx.fillStyle = "rgba(15, 18, 24, 0.56)";
      wfCtx.beginPath();
      wfCtx.moveTo(WF_PAD.left + pw, WF_PAD.top);
      wfCtx.lineTo(foX, WF_PAD.top);
      wfCtx.quadraticCurveTo(WF_PAD.left + pw - (WF_PAD.left + pw - foX) * 0.25, WF_PAD.top + ph * 0.35, WF_PAD.left + pw, WF_PAD.top + ph);
      wfCtx.closePath();
      wfCtx.fill();

      wfCtx.strokeStyle = "#f59e0b";
      wfCtx.lineWidth = 1.5;
      wfCtx.beginPath();
      wfCtx.moveTo(foX, WF_PAD.top);
      wfCtx.quadraticCurveTo(WF_PAD.left + pw - (WF_PAD.left + pw - foX) * 0.25, WF_PAD.top + ph * 0.35, WF_PAD.left + pw, WF_PAD.top + ph);
      wfCtx.stroke();
    }

    // Fade handles (amber triangles at top)
    wfCtx.fillStyle = "#f59e0b";
    wfCtx.beginPath();
    wfCtx.moveTo(fiX, WF_PAD.top - 1);
    wfCtx.lineTo(fiX + 7, WF_PAD.top + 6);
    wfCtx.lineTo(fiX - 4, WF_PAD.top + 6);
    wfCtx.closePath();
    wfCtx.fill();

    wfCtx.beginPath();
    wfCtx.moveTo(foX, WF_PAD.top - 1);
    wfCtx.lineTo(foX + 4, WF_PAD.top + 6);
    wfCtx.lineTo(foX - 7, WF_PAD.top + 6);
    wfCtx.closePath();
    wfCtx.fill();

    // 4. Volume / Gain Automation Envelope Curve (synchronized with clip.audio.gain_db!)
    wfCtx.strokeStyle = "#38bdf8";
    wfCtx.lineWidth = 1.8;
    wfCtx.beginPath();
    for (let i = 0; i <= 100; i++) {
      const t = (i / 100) * durTicks;
      const g = evaluateScalarKeyframes(curGainKfs, curGainStatic, t);
      const x = WF_PAD.left + (i / 100) * pw;
      const y = dbToWfY(g);
      if (i === 0) wfCtx.moveTo(x, y);
      else wfCtx.lineTo(x, y);
    }
    wfCtx.stroke();

    // Draw Gain Envelope Nodes
    curGainKfs.forEach((kf, idx) => {
      const x = WF_PAD.left + (kf.tick / durTicks) * pw;
      const y = dbToWfY(kf.value);
      const isSel = idx === selectedEnvIdx;
      wfCtx.beginPath();
      wfCtx.arc(x, y, isSel ? 5.5 : 4.2, 0, Math.PI * 2);
      wfCtx.fillStyle = isSel ? "#f59e0b" : "#38bdf8";
      wfCtx.fill();
      wfCtx.strokeStyle = "#ffffff";
      wfCtx.lineWidth = 1.3;
      wfCtx.stroke();
    });

    // 5. Playhead red line
    const lt = Math.max(0, Math.min(durTicks, globalPlayheadTick - activeClip.timeline_start));
    const px = WF_PAD.left + (lt / durTicks) * pw;
    wfCtx.strokeStyle = "#e0483e";
    wfCtx.lineWidth = 1.5;
    wfCtx.beginPath();
    wfCtx.moveTo(px, WF_PAD.top - 4);
    wfCtx.lineTo(px, WF_PAD.top + ph + 2);
    wfCtx.stroke();

    // Bottom legend
    wfCtx.fillStyle = "#8a919e";
    wfCtx.font = "9px 'JetBrains Mono', monospace";
    wfCtx.textAlign = "left";
    wfCtx.textBaseline = "bottom";
    wfCtx.fillText(`F-In ${curFadeInMs}ms`, WF_PAD.left + 2, h - 2);
    wfCtx.textAlign = "center";
    wfCtx.fillText("Doppelklick = Volume-Punkt · Rechtsklick = Löschen", w / 2, h - 2);
    wfCtx.textAlign = "right";
    wfCtx.fillText(`F-Out ${curFadeOutMs}ms`, w - WF_PAD.right - 2, h - 2);
  }

  // =========================================================================
  // 3-BAND PARAMETRIC EQ + HPF FREQUENCY RESPONSE CANVAS (20 Hz – 20 kHz)
  // =========================================================================

  function drawEqCurve() {
    const dpr = window.devicePixelRatio || 1;
    const w = eqCanvas.clientWidth || 320;
    const h = eqCanvas.clientHeight || 96;
    if (eqCanvas.width !== Math.round(w * dpr) || eqCanvas.height !== Math.round(h * dpr)) {
      eqCanvas.width = Math.round(w * dpr);
      eqCanvas.height = Math.round(h * dpr);
    }
    eqCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const padL = 28;
    const padR = 8;
    const padT = 8;
    const padB = 16;
    const pw = Math.max(40, w - padL - padR);
    const ph = Math.max(24, h - padT - padB);

    eqCtx.fillStyle = "#101318";
    eqCtx.fillRect(0, 0, w, h);

    const fMin = 20;
    const fMax = 20000;
    const logMin = Math.log10(fMin);
    const logMax = Math.log10(fMax);
    const freqToX = (f: number) => padL + ((Math.log10(f) - logMin) / (logMax - logMin)) * pw;
    const dbToY = (db: number) => padT + (1 - (Math.max(-18, Math.min(18, db)) + 18) / 36) * ph;

    // Grid (dB)
    eqCtx.font = "9px 'JetBrains Mono', monospace";
    eqCtx.textAlign = "right";
    eqCtx.textBaseline = "middle";
    for (const db of [-12, 0, 12]) {
      const y = dbToY(db);
      eqCtx.strokeStyle = db === 0 ? "rgba(255,255,255,0.22)" : "rgba(255,255,255,0.07)";
      eqCtx.beginPath();
      eqCtx.moveTo(padL, y);
      eqCtx.lineTo(padL + pw, y);
      eqCtx.stroke();
      eqCtx.fillStyle = "#7c8492";
      eqCtx.fillText(`${db > 0 ? "+" : ""}${db}`, padL - 4, y);
    }

    // Frequency vertical grid
    eqCtx.textAlign = "center";
    eqCtx.textBaseline = "top";
    for (const [f, lbl] of [
      [50, "50"],
      [120, "120"],
      [500, "500"],
      [1000, "1k"],
      [4000, "4k"],
      [8000, "8k"],
      [16000, "16k"],
    ] as const) {
      const x = freqToX(f);
      eqCtx.strokeStyle = "rgba(255,255,255,0.06)";
      eqCtx.beginPath();
      eqCtx.moveTo(x, padT);
      eqCtx.lineTo(x, padT + ph);
      eqCtx.stroke();
      eqCtx.fillStyle = "#6f7785";
      eqCtx.fillText(lbl, x, padT + ph + 3);
    }

    // Active biquads
    const sr = 48000;
    const filters: BiquadCoeff[] = [];
    if (curDsp.hpf_hz >= 20) filters.push(bqHighPass(sr, curDsp.hpf_hz, Math.SQRT1_2));
    if (Math.abs(curDsp.eq_low_db) >= 0.05) filters.push(bqLowShelf(sr, 120, 0.7, curDsp.eq_low_db));
    if (Math.abs(curDsp.eq_mid_db) >= 0.05) filters.push(bqPeaking(sr, curDsp.eq_mid_hz, 1.0, curDsp.eq_mid_db));
    if (Math.abs(curDsp.eq_high_db) >= 0.05) filters.push(bqHighShelf(sr, 8000, 0.7, curDsp.eq_high_db));

    // Plot summed curve
    eqCtx.beginPath();
    const zeroY = dbToY(0);
    for (let i = 0; i <= 140; i++) {
      const frac = i / 140;
      const f = Math.pow(10, logMin + frac * (logMax - logMin));
      let db = 0;
      for (const flt of filters) db += biquadMagDb(flt, f, sr);
      const x = padL + frac * pw;
      const y = dbToY(db);
      if (i === 0) eqCtx.moveTo(x, y);
      else eqCtx.lineTo(x, y);
    }
    eqCtx.strokeStyle = "#38bdf8";
    eqCtx.lineWidth = 2;
    eqCtx.stroke();

    // Fill toward 0 dB line
    eqCtx.lineTo(padL + pw, zeroY);
    eqCtx.lineTo(padL, zeroY);
    eqCtx.closePath();
    eqCtx.fillStyle = "rgba(56, 189, 248, 0.16)";
    eqCtx.fill();

    // Band dots (Low 120 Hz, Mid @ eq_mid_hz, High 8 kHz)
    for (const [f, g, col] of [
      [120, curDsp.eq_low_db, "#f59e0b"],
      [curDsp.eq_mid_hz, curDsp.eq_mid_db, "#22c55e"],
      [8000, curDsp.eq_high_db, "#a855f7"],
    ] as const) {
      const x = freqToX(f);
      const y = dbToY(g);
      eqCtx.beginPath();
      eqCtx.arc(x, y, 4, 0, Math.PI * 2);
      eqCtx.fillStyle = col;
      eqCtx.fill();
      eqCtx.strokeStyle = "#ffffff";
      eqCtx.lineWidth = 1.2;
      eqCtx.stroke();
    }
  }

  // =========================================================================
  // SERVER COMMIT HELPERS
  // =========================================================================

  async function commitAudioEditor(opts: { includeStaticGain?: boolean; hint?: string } = {}) {
    if (!activeClip) return;
    const payload: Record<string, unknown> = {
      clip_id: activeClip.id,
      bus: selClipBus.value,
      muted: chkClipMute.checked,
      pan: Number(slPan.value) || 0,
      fade_in_ms: Math.max(0, Math.round(curFadeInMs)),
      fade_out_ms: Math.max(0, Math.round(curFadeOutMs)),
      j_cut_ms: Math.max(0, Number(inJCut.value) || 0),
      l_cut_ms: Math.max(0, Number(inLCut.value) || 0),
      dsp: curDsp,
    };
    if (opts.includeStaticGain) {
      payload.static_gain_db = Number(slGain.value) || 0;
    }
    try {
      await cb.fetchJson("/api/clip/audio", {
        method: "POST",
        body: JSON.stringify(payload),
      });
      await cb.refreshState();
      await cb.refreshAudioMix();
      await cb.refreshAudioMixer();
      await refreshActiveAnalysis();
      const msg = opts.hint ?? `Audio-DSP für ${activeClip.id} angewendet`;
      setStatus(msg);
      cb.setStatusHint(msg);
    } catch (err) {
      setStatus(`Audio-Update fehlgeschlagen: ${String(err)}`);
    }
  }

  async function commitGainEnvelope(hint?: string) {
    if (!activeClip) return;
    const list = curGainKfs.slice().sort((a, b) => a.tick - b.tick);
    try {
      await cb.fetchJson("/api/clip/keyframes", {
        method: "POST",
        body: JSON.stringify({
          clip_id: activeClip.id,
          channel: "gain_db",
          keyframes: list,
          static_value: list.length === 0 ? curGainStatic : undefined,
        }),
      });
      await cb.refreshState();
      await cb.refreshAudioMix();
      await cb.refreshAudioMixer();
      await refreshActiveAnalysis();
      const msg = hint ?? `Gain-Automation gespeichert (${list.length} Punkte)`;
      setStatus(msg);
      cb.setStatusHint(msg);
    } catch (err) {
      setStatus(`Gain-Automation Fehler: ${String(err)}`);
    }
  }

  // =========================================================================
  // WAVEFORM POINTER INTERACTIONS (FADES, VOLUME ENVELOPE, SCRUB)
  // =========================================================================

  function wfPos(e: PointerEvent | MouseEvent) {
    const r = wfCanvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  wfCanvas.addEventListener("pointerdown", (e) => {
    if (!activeClip || e.button !== 0) return;
    const { x, y } = wfPos(e);
    const { pw } = wfRect();
    const durTicks = Math.max(1, activeClip.duration);
    const durMs = durTicks / TICKS_PER_MS;

    // 1. Check Fade-In / Fade-Out top handles
    const fiX = WF_PAD.left + Math.min(0.49, curFadeInMs / Math.max(1, durMs)) * pw;
    const foX = WF_PAD.left + (1 - Math.min(0.49, curFadeOutMs / Math.max(1, durMs))) * pw;
    if (y <= WF_PAD.top + 14) {
      if (Math.abs(x - fiX) <= 12) {
        wfDrag = { kind: "fade_in" };
        wfCanvas.setPointerCapture(e.pointerId);
        return;
      }
      if (Math.abs(x - foX) <= 12) {
        wfDrag = { kind: "fade_out" };
        wfCanvas.setPointerCapture(e.pointerId);
        return;
      }
    }

    // 2. Check Volume Envelope Nodes
    for (let i = 0; i < curGainKfs.length; i++) {
      const kx = WF_PAD.left + (curGainKfs[i].tick / durTicks) * pw;
      const ky = dbToWfY(curGainKfs[i].value);
      if (Math.hypot(x - kx, y - ky) <= 10) {
        selectedEnvIdx = i;
        wfDrag = { kind: "env_kf", idx: i };
        wfCanvas.setPointerCapture(e.pointerId);
        drawWaveform();
        return;
      }
    }

    // 3. Scrub Playhead
    wfDrag = { kind: "playhead" };
    wfCanvas.setPointerCapture(e.pointerId);
    const frac = Math.max(0, Math.min(1, (x - WF_PAD.left) / pw));
    cb.seekPlayhead(activeClip.timeline_start + Math.round(frac * durTicks));
  });

  wfCanvas.addEventListener("pointermove", (e) => {
    if (!wfDrag || !activeClip) return;
    const { x, y } = wfPos(e);
    const { pw } = wfRect();
    const durTicks = Math.max(1, activeClip.duration);
    const durMs = durTicks / TICKS_PER_MS;
    const frac = Math.max(0, Math.min(1, (x - WF_PAD.left) / pw));

    if (wfDrag.kind === "playhead") {
      cb.seekPlayhead(activeClip.timeline_start + Math.round(frac * durTicks));
    } else if (wfDrag.kind === "fade_in") {
      curFadeInMs = Math.round(Math.min(0.49, frac) * durMs);
      inFadeIn.value = String(curFadeInMs);
      drawWaveform();
    } else if (wfDrag.kind === "fade_out") {
      curFadeOutMs = Math.round(Math.min(0.49, 1 - frac) * durMs);
      inFadeOut.value = String(curFadeOutMs);
      drawWaveform();
    } else if (wfDrag.kind === "env_kf") {
      const kf = curGainKfs[wfDrag.idx];
      if (!kf) return;
      kf.tick = Math.round(frac * durTicks);
      kf.value = wfYToDb(y);
      curGainKfs.sort((a, b) => a.tick - b.tick);
      selectedEnvIdx = curGainKfs.indexOf(kf);
      wfDrag = { kind: "env_kf", idx: selectedEnvIdx };
      setStatus(`Gain-Punkt: ${(kf.tick / TICKS_PER_SEC).toFixed(2)}s · ${kf.value >= 0 ? "+" : ""}${kf.value.toFixed(1)} dB`);
      drawWaveform();
    }
  });

  const endWfDrag = (e: PointerEvent, commit: boolean) => {
    if (!wfDrag) return;
    const done = wfDrag;
    wfDrag = null;
    try {
      wfCanvas.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
    if (!commit) return;
    if (done.kind === "fade_in" || done.kind === "fade_out") {
      void commitAudioEditor({ hint: `Audio Fade aktualisiert (In ${curFadeInMs}ms / Out ${curFadeOutMs}ms)` });
    } else if (done.kind === "env_kf") {
      void commitGainEnvelope();
    }
  };
  wfCanvas.addEventListener("pointerup", (e) => endWfDrag(e, true));
  wfCanvas.addEventListener("pointercancel", (e) => endWfDrag(e, false));

  // Double-click on waveform -> add Volume Envelope Keyframe!
  wfCanvas.addEventListener("dblclick", (e) => {
    if (!activeClip) return;
    const { x, y } = wfPos(e);
    const { pw } = wfRect();
    const durTicks = Math.max(1, activeClip.duration);
    const frac = Math.max(0, Math.min(1, (x - WF_PAD.left) / pw));
    const tick = Math.round(frac * durTicks);
    const db = wfYToDb(y);
    const kf: ScalarKeyframe = { tick, value: db, interpolation: { mode: "linear" } };
    curGainKfs.push(kf);
    curGainKfs.sort((a, b) => a.tick - b.tick);
    selectedEnvIdx = curGainKfs.indexOf(kf);
    drawWaveform();
    void commitGainEnvelope(`Volume-Punkt gesetzt @ ${(tick / TICKS_PER_SEC).toFixed(2)}s (${db >= 0 ? "+" : ""}${db.toFixed(1)} dB)`);
  });

  // Right-click on waveform -> remove nearest Volume Envelope Keyframe
  wfCanvas.addEventListener("contextmenu", (e) => {
    if (!activeClip || curGainKfs.length === 0) return;
    e.preventDefault();
    const { x, y } = wfPos(e);
    const { pw } = wfRect();
    const durTicks = Math.max(1, activeClip.duration);
    let bestIdx = -1;
    let bestDist = 18;
    curGainKfs.forEach((kf, idx) => {
      const kx = WF_PAD.left + (kf.tick / durTicks) * pw;
      const ky = dbToWfY(kf.value);
      const d = Math.hypot(x - kx, y - ky);
      if (d < bestDist) {
        bestDist = d;
        bestIdx = idx;
      }
    });
    if (bestIdx >= 0) {
      curGainKfs.splice(bestIdx, 1);
      selectedEnvIdx = -1;
      drawWaveform();
      void commitGainEnvelope("Volume-Punkt entfernt");
    }
  });

  // =========================================================================
  // UI EVENT BINDINGS
  // =========================================================================

  clipSelect.addEventListener("change", () => {
    const found = clipsList.find((c) => c.clip.id === clipSelect.value);
    syncControlsFromClip(found ? found.clip : null);
    void refreshActiveAnalysis();
  });

  slGain.addEventListener("input", () => {
    const v = Number(slGain.value);
    valGain.textContent = `${v >= 0 ? "+" : ""}${v.toFixed(1)} dB`;
    curGainStatic = v;
    curGainKfs = [];
    drawWaveform();
  });
  slGain.addEventListener("change", () => void commitAudioEditor({ includeStaticGain: true, hint: `Clip-Gain: ${Number(slGain.value).toFixed(1)} dB` }));
  slGain.addEventListener("dblclick", () => {
    slGain.value = "0.0";
    valGain.textContent = "+0.0 dB";
    curGainStatic = 0;
    curGainKfs = [];
    void commitAudioEditor({ includeStaticGain: true, hint: "Clip-Gain auf 0.0 dB zurückgesetzt" });
  });

  slPan.addEventListener("input", () => {
    valPan.textContent = formatPan(Number(slPan.value));
  });
  slPan.addEventListener("change", () => void commitAudioEditor({ hint: `Stereo-Pan: ${formatPan(Number(slPan.value))}` }));
  slPan.addEventListener("dblclick", () => {
    slPan.value = "0";
    valPan.textContent = "C";
    void commitAudioEditor({ hint: "Stereo-Pan auf Center zurückgesetzt" });
  });

  inFadeIn.addEventListener("change", () => {
    curFadeInMs = Math.max(0, Number(inFadeIn.value) || 0);
    drawWaveform();
    void commitAudioEditor();
  });
  inFadeOut.addEventListener("change", () => {
    curFadeOutMs = Math.max(0, Number(inFadeOut.value) || 0);
    drawWaveform();
    void commitAudioEditor();
  });
  inJCut.addEventListener("change", () => void commitAudioEditor({ hint: `J-Cut Pre-Roll: ${inJCut.value} ms` }));
  inLCut.addEventListener("change", () => void commitAudioEditor({ hint: `L-Cut Tail: ${inLCut.value} ms` }));

  // EQ + HPF + Dynamics sliders
  const readDspFromUi = () => {
    curDsp = {
      hpf_hz: Number(slHpf.value) || 0,
      eq_low_db: Number(slEqLow.value) || 0,
      eq_mid_hz: Number(slEqMidHz.value) || 1200,
      eq_mid_db: Number(slEqMid.value) || 0,
      eq_high_db: Number(slEqHigh.value) || 0,
      comp_enabled: chkComp.checked,
      comp_threshold_db: Number(slCompThresh.value) || -18,
      comp_ratio: Number(slCompRatio.value) || 3,
      denoise_enabled: chkDenoise.checked,
      noise_gate_db: Number(slGate.value) || -44,
      deesser_strength: (Number(slDeess.value) || 0) / 100,
    };
    syncDspSliders();
    drawEqCurve();
  };

  for (const el of [slHpf, slEqLow, slEqMid, slEqMidHz, slEqHigh, slCompThresh, slCompRatio, slGate, slDeess]) {
    el.addEventListener("input", readDspFromUi);
    el.addEventListener("change", () => {
      readDspFromUi();
      void commitAudioEditor();
    });
  }
  for (const chk of [chkComp, chkDenoise]) {
    chk.addEventListener("change", () => {
      readDspFromUi();
      void commitAudioEditor();
    });
  }

  // Render 1-Click DSP Presets
  presetStrip.innerHTML = "";
  for (const p of DSP_PRESETS) {
    const b = document.createElement("button");
    b.className = "kf-preset-btn";
    b.textContent = p.label;
    b.addEventListener("click", () => {
      if (!activeClip) return;
      curDsp = { ...p.dsp };
      syncDspSliders();
      drawEqCurve();
      void commitAudioEditor({ hint: `Audio-Preset „${p.label}“ angewendet` });
    });
    presetStrip.appendChild(b);
  }

  // Normalize Clip (LUFS / Peak)
  async function runNormalize(mode: "lufs" | "peak", targetDb: number) {
    if (!activeClip) return;
    setStatus(`Normalisiere Clip (${mode.toUpperCase()} → ${targetDb} dB)…`);
    try {
      const res = await cb.fetchJson<{ applied: boolean; message: string }>("/api/audio/clip_normalize", {
        method: "POST",
        body: JSON.stringify({ clip_id: activeClip.id, mode, target_db: targetDb }),
      });
      setStatus(res.message);
      if (res.applied) {
        await cb.refreshState();
        await cb.refreshAudioMix();
        await cb.refreshAudioMixer();
        await refreshActiveAnalysis();
        cb.setStatusHint(res.message);
      }
    } catch (err) {
      setStatus(`Normalisierung fehlgeschlagen: ${String(err)}`);
    }
  }

  btnNormLufs.addEventListener("click", () => void runNormalize("lufs", -16.0));
  btnNormPeak.addEventListener("click", () => void runNormalize("peak", -1.0));

  btnSplit.addEventListener("click", async () => {
    if (!activeClip) return;
    const t = cb.getPlayheadTick();
    if (t <= activeClip.timeline_start || t >= activeClip.timeline_start + activeClip.duration) {
      setStatus("Playhead liegt außerhalb des gewählten Audio-Clips.");
      return;
    }
    try {
      await cb.fetchJson("/api/timeline/split", {
        method: "POST",
        body: JSON.stringify({ clip_id: activeClip.id, split_at_tick: t }),
      });
      await cb.refreshState();
      await cb.refreshAudioMix();
      setStatus(`Clip ${activeClip.id} am Playhead geschnitten (Undo-fähig)`);
      cb.setStatusHint(`Audio-Clip ${activeClip.id} geteilt`);
    } catch (err) {
      setStatus(`Split fehlgeschlagen: ${String(err)}`);
    }
  });

  btnOpenKf.addEventListener("click", () => {
    close();
    cb.openGainKeyframes();
  });

  // Popup open / close / drag titlebar / waveform zoom / play / undo / bus & mute
  let winOffsetX = 0;
  let winOffsetY = 0;

  function open(preferredClipId?: string | null) {
    modalBackdrop.classList.remove("hidden");
    if (preferredClipId) {
      const found = clipsList.find((c) => c.clip.id === preferredClipId);
      if (found) {
        clipSelect.value = found.clip.id;
        syncControlsFromClip(found.clip);
      }
    }
    tcReadout.textContent = cb.formatTc(globalPlayheadTick);
    btnPlay.textContent = cb.isPlaying() ? "❚❚ Pause" : "▶ Play";
    requestAnimationFrame(() => {
      drawWaveform();
      drawEqCurve();
    });
    void refreshActiveAnalysis();
  }

  function close() {
    modalBackdrop.classList.add("hidden");
  }

  function isOpen(): boolean {
    return !modalBackdrop.classList.contains("hidden");
  }

  btnClose.addEventListener("click", close);
  modalBackdrop.addEventListener("click", (e) => {
    if (e.target === modalBackdrop) close();
  });
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && isOpen()) close();
  });

  // Draggable popup titlebar
  let dragWin: { startX: number; startY: number; origX: number; origY: number } | null = null;
  titlebar.addEventListener("pointerdown", (e) => {
    if ((e.target as HTMLElement).closest("button, select, input")) return;
    dragWin = { startX: e.clientX, startY: e.clientY, origX: winOffsetX, origY: winOffsetY };
    titlebar.setPointerCapture(e.pointerId);
  });
  titlebar.addEventListener("pointermove", (e) => {
    if (!dragWin) return;
    winOffsetX = dragWin.origX + (e.clientX - dragWin.startX);
    winOffsetY = dragWin.origY + (e.clientY - dragWin.startY);
    popupWindow.style.transform = `translate(${winOffsetX}px, ${winOffsetY}px)`;
  });
  const endTitleDrag = (e: PointerEvent) => {
    if (!dragWin) return;
    dragWin = null;
    try {
      titlebar.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
  };
  titlebar.addEventListener("pointerup", endTitleDrag);
  titlebar.addEventListener("pointercancel", endTitleDrag);
  titlebar.addEventListener("dblclick", (e) => {
    if ((e.target as HTMLElement).closest("button, select, input")) return;
    winOffsetX = 0;
    winOffsetY = 0;
    popupWindow.style.transform = "";
  });

  // Waveform horizontal zoom (1x..8x)
  slWfZoom.addEventListener("input", () => {
    const z = Number(slWfZoom.value) || 1;
    valWfZoom.textContent = `${z.toFixed(1)}×`;
    wfCanvas.style.width = `${Math.round(z * 100)}%`;
    wfScroll.style.overflowX = z > 1.01 ? "auto" : "hidden";
    drawWaveform();
  });

  btnPlay.addEventListener("click", () => cb.togglePlay());
  btnUndo.addEventListener("click", async () => {
    await cb.doUndo();
    await refreshActiveAnalysis();
  });
  selClipBus.addEventListener("change", () => void commitAudioEditor({ hint: `Audio-Bus: ${selClipBus.value}` }));
  chkClipMute.addEventListener("change", () => void commitAudioEditor({ hint: chkClipMute.checked ? "Audio-Clip stumm" : "Audio-Clip aktiv" }));

  slSilThresh.addEventListener("input", () => {
    valSilThresh.textContent = `${slSilThresh.value} dB`;
  });
  btnDetectSil.addEventListener("click", () => void refreshActiveAnalysis());

  btnCutSil.addEventListener("click", async () => {
    if (!activeClip) return;
    const thresh = Number(slSilThresh.value) || -38;
    setStatus("Schneide Stille-Pausen atomar heraus…");
    try {
      const res = await cb.fetchJson<{ removed_count: number; message: string }>("/api/audio/clip_remove_silences", {
        method: "POST",
        body: JSON.stringify({
          clip_id: activeClip.id,
          threshold_db: thresh,
          min_ms: 320,
          pad_ms: 60,
        }),
      });
      setStatus(res.message);
      if (res.removed_count > 0) {
        await cb.refreshState();
        await cb.refreshAudioMix();
        await cb.refreshAudioMixer();
        await refreshActiveAnalysis();
        cb.setStatusHint(res.message);
      }
    } catch (err) {
      setStatus(`Stille-Schnitt fehlgeschlagen: ${String(err)}`);
    }
  });

  // Live Sidechain Auto-Ducking (Music Bus)
  const commitDucking = async () => {
    const enabled = chkDuck.checked;
    const depth = Number(slDuckDepth.value) || -14;
    const look = Number(slDuckLook.value) || 120;
    try {
      await cb.fetchJson("/api/audio/bus_ducking", {
        method: "POST",
        body: JSON.stringify({
          bus: "music",
          enabled,
          source_bus: "voice",
          depth_db: depth,
          lookahead_ms: look,
        }),
      });
      await cb.refreshAudioMix();
      await cb.refreshAudioMixer();
      cb.setStatusHint(enabled ? `Auto-Ducking aktiv: Music ${depth} dB bei Sprache` : "Auto-Ducking deaktiviert");
    } catch (err) {
      setStatus(`Auto-Ducking Fehler: ${String(err)}`);
    }
  };
  chkDuck.addEventListener("change", () => void commitDucking());
  slDuckDepth.addEventListener("input", () => {
    valDuckDepth.textContent = `${slDuckDepth.value} dB`;
  });
  slDuckDepth.addEventListener("change", () => void commitDucking());
  slDuckLook.addEventListener("input", () => {
    valDuckLook.textContent = `${slDuckLook.value} ms`;
  });
  slDuckLook.addEventListener("change", () => void commitDucking());

  const ro = new ResizeObserver(() => {
    drawWaveform();
    drawEqCurve();
  });
  ro.observe(wfCanvas);
  ro.observe(eqCanvas);

  return {
    open,
    close,
    isOpen,
    syncClips(allClips, selectedClipId, musicDucking) {
      clipsList = allClips;
      const prevId = activeClip?.id ?? null;
      clipSelect.innerHTML = "";
      if (allClips.length === 0) {
        const opt = document.createElement("option");
        opt.value = "";
        opt.textContent = "Keine Clips auf Timeline";
        clipSelect.appendChild(opt);
        syncControlsFromClip(null);
      } else {
        for (const item of allClips) {
          const opt = document.createElement("option");
          opt.value = item.clip.id;
          opt.textContent = item.label;
          clipSelect.appendChild(opt);
        }
        const preferred =
          allClips.find((c) => c.clip.id === selectedClipId) ??
          allClips.find((c) => c.clip.id === prevId) ??
          allClips[0];
        clipSelect.value = preferred.clip.id;
        const changedClip = preferred.clip.id !== prevId;
        syncControlsFromClip(preferred.clip);
        if (isOpen() && (changedClip || !analysis)) {
          void refreshActiveAnalysis();
        }
      }

      if (musicDucking) {
        chkDuck.checked = Boolean(musicDucking.enabled);
        slDuckDepth.value = String(Math.round(musicDucking.depth_db));
        valDuckDepth.textContent = `${Math.round(musicDucking.depth_db)} dB`;
        slDuckLook.value = String(Math.round(musicDucking.lookahead_ms));
        valDuckLook.textContent = `${Math.round(musicDucking.lookahead_ms)} ms`;
      }
    },
    updatePlayhead(globalTick: number) {
      globalPlayheadTick = globalTick;
      tcReadout.textContent = cb.formatTc(globalTick);
      if (activeClip && isOpen()) drawWaveform();
    },
    syncPlayState(playing: boolean) {
      btnPlay.textContent = playing ? "❚❚ Pause" : "▶ Play";
    },
    refreshActiveAnalysis,
  };
}
