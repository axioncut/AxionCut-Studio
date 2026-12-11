//! Declarative AetherCut Project Intermediate Representation (IR) v1.0.

use crate::anim::Animatable;
use crate::dag::EffectDag;
use crate::time::{FrameRate, Tick, TICKS_PER_MS, TICKS_PER_SEC};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const IR_SCHEMA_VERSION: &str = "1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum WorkingColorSpace {
    #[default]
    LinearRec709,
    AcesCgLinear,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum OutputColorSpace {
    #[default]
    Rec709,
    Srgb,
    Rec2020Pq,
}


#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CanvasSpec {
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    #[serde(default)]
    pub working_colorspace: WorkingColorSpace,
    #[serde(default)]
    pub output_colorspace: OutputColorSpace,
    #[serde(default = "default_sample_rate")]
    pub audio_sample_rate: u32,
    #[serde(default = "default_loudness_lufs")]
    pub loudness_target_lufs: f32,
}

fn default_sample_rate() -> u32 {
    48_000
}
fn default_loudness_lufs() -> f32 {
    -16.0
}

impl Default for CanvasSpec {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: FrameRate::FPS_30,
            working_colorspace: WorkingColorSpace::LinearRec709,
            output_colorspace: OutputColorSpace::Rec709,
            audio_sample_rate: 48_000,
            loudness_target_lufs: -16.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BrandKit {
    pub primary_hex: String,
    pub accent_hex: String,
    pub font_heading: String,
    pub font_body: String,
    #[serde(default)]
    pub logo_asset_id: Option<String>,
}

impl Default for BrandKit {
    fn default() -> Self {
        Self {
            primary_hex: "#1E40AF".into(),
            accent_hex: "#F59E0B".into(),
            font_heading: "Inter Bold".into(),
            font_body: "Inter Regular".into(),
            logo_asset_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Video,
    Audio,
    Image,
    SlidePdf,
    HtmlTemplate,
    Lut3d,
    Font,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorBranch {
    /// Camera footage (Log / Rec.709 scene-referred)
    Camera,
    /// Slides, screencasts, Vello, HTML (display-referred, bypasses cinema ODT!)
    Graphics,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetRecord {
    pub id: String,
    pub path: String,
    pub sha256: String,
    pub kind: AssetKind,
    pub color_branch: ColorBranch,
    pub duration_ticks: Tick,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<FrameRate>,
    #[serde(default)]
    pub is_vfr: bool,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    GraphicsNative,
    GraphicsWeb,
    Adjustment,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
    SoftLight,
}


#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transform2D {
    #[serde(default = "default_vec2_zero")]
    pub position: Animatable<[f32; 2]>,
    #[serde(default = "default_vec2_one")]
    pub scale: Animatable<[f32; 2]>,
    #[serde(default)]
    pub rotation_deg: Animatable<f32>,
    #[serde(default = "default_anchor_center")]
    pub anchor: [f32; 2],
    #[serde(default = "default_opacity")]
    pub opacity: Animatable<f32>,
    /// Normalized crop `[left, top, right, bottom]` in `0.0..1.0`.
    #[serde(default)]
    pub crop: [f32; 4],
}

fn default_vec2_zero() -> Animatable<[f32; 2]> {
    Animatable::Static([0.0, 0.0])
}
fn default_vec2_one() -> Animatable<[f32; 2]> {
    Animatable::Static([1.0, 1.0])
}
fn default_anchor_center() -> [f32; 2] {
    [0.5, 0.5]
}
fn default_opacity() -> Animatable<f32> {
    Animatable::Static(1.0)
}

impl Default for Transform2D {
    fn default() -> Self {
        Self {
            position: default_vec2_zero(),
            scale: default_vec2_one(),
            rotation_deg: Animatable::Static(0.0),
            anchor: default_anchor_center(),
            opacity: default_opacity(),
            crop: [0.0, 0.0, 0.0, 0.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum AudioBusId {
    #[default]
    Voice,
    Screencast,
    Music,
    Sfx,
    Ambience,
}


fn default_eq_mid_hz() -> f32 {
    1200.0
}
fn default_comp_threshold() -> f32 {
    -18.0
}
fn default_comp_ratio() -> f32 {
    3.0
}
fn default_noise_gate_db() -> f32 {
    -44.0
}

/// Non-destructive per-clip audio DSP chain evaluated at 48 kHz / 32-bit float.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipAudioDsp {
    /// Butterworth high-pass filter cutoff in Hz (0.0 = off; typical voice: 80–120 Hz).
    #[serde(default)]
    pub hpf_hz: f32,
    /// Low-shelf EQ gain in dB at 120 Hz (`-12.0..=+12.0`).
    #[serde(default)]
    pub eq_low_db: f32,
    /// Mid peaking EQ center frequency in Hz (`200.0..=6000.0`).
    #[serde(default = "default_eq_mid_hz")]
    pub eq_mid_hz: f32,
    /// Mid peaking EQ gain in dB (`-12.0..=+12.0`).
    #[serde(default)]
    pub eq_mid_db: f32,
    /// High-shelf EQ gain in dB at 8000 Hz (`-12.0..=+12.0`).
    #[serde(default)]
    pub eq_high_db: f32,
    /// Soft-knee RMS compressor enabled.
    #[serde(default)]
    pub comp_enabled: bool,
    /// Compressor threshold in dBFS (`-40.0..=0.0`).
    #[serde(default = "default_comp_threshold")]
    pub comp_threshold_db: f32,
    /// Compressor ratio (`1.0..=12.0`).
    #[serde(default = "default_comp_ratio")]
    pub comp_ratio: f32,
    /// Zero-VRAM downward-expander / noise gate denoiser enabled.
    #[serde(default)]
    pub denoise_enabled: bool,
    /// Noise gate threshold in dBFS (`-60.0..=-18.0`).
    #[serde(default = "default_noise_gate_db")]
    pub noise_gate_db: f32,
    /// Split-band 6.5 kHz de-esser strength (`0.0..=1.0`).
    #[serde(default)]
    pub deesser_strength: f32,
}

impl Default for ClipAudioDsp {
    fn default() -> Self {
        Self {
            hpf_hz: 0.0,
            eq_low_db: 0.0,
            eq_mid_hz: default_eq_mid_hz(),
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            comp_enabled: false,
            comp_threshold_db: default_comp_threshold(),
            comp_ratio: default_comp_ratio(),
            denoise_enabled: false,
            noise_gate_db: default_noise_gate_db(),
            deesser_strength: 0.0,
        }
    }
}

impl ClipAudioDsp {
    /// Returns true when all DSP stages are neutral/disabled so mixer skips per-clip DSP buffer work.
    pub fn is_bypassed(&self) -> bool {
        self.hpf_hz < 20.0
            && self.eq_low_db.abs() < 0.05
            && self.eq_mid_db.abs() < 0.05
            && self.eq_high_db.abs() < 0.05
            && !self.comp_enabled
            && !self.denoise_enabled
            && self.deesser_strength < 0.01
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipAudioSpec {
    #[serde(default)]
    pub bus: AudioBusId,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub gain_db: Animatable<f32>,
    /// Constant-power stereo pan (`-1.0` = hard left, `0.0` = center, `+1.0` = hard right).
    #[serde(default)]
    pub pan: f32,
    /// J-Cut / L-Cut: independent audio start offset relative to `timeline_start` (negative = J-cut pre-roll).
    #[serde(default)]
    pub audio_in_offset_ticks: Tick,
    /// J-Cut / L-Cut: independent audio end extension relative to `timeline_start + duration` (positive = L-cut tail).
    #[serde(default)]
    pub audio_out_offset_ticks: Tick,
    /// Automatic micro-crossfade at clip start (default 5 ms = 35_280_000 ticks).
    #[serde(default = "default_cut_fade")]
    pub fade_in_ticks: Tick,
    /// Automatic micro-crossfade at clip end (default 5 ms).
    #[serde(default = "default_cut_fade")]
    pub fade_out_ticks: Tick,
    /// Optional clock-drift compensation in parts-per-million (computed by VAD+GCC-PHAT+RANSAC).
    #[serde(default)]
    pub drift_ppm: f64,
    /// Per-clip non-destructive audio DSP chain (HPF, 3-Band EQ, Compressor, Noise Gate, De-Esser).
    #[serde(default)]
    pub dsp: ClipAudioDsp,
}

fn default_cut_fade() -> Tick {
    5 * TICKS_PER_MS
}

impl Default for ClipAudioSpec {
    fn default() -> Self {
        Self {
            bus: AudioBusId::Voice,
            muted: false,
            gain_db: Animatable::Static(0.0),
            pan: 0.0,
            audio_in_offset_ticks: 0,
            audio_out_offset_ticks: 0,
            fade_in_ticks: default_cut_fade(),
            fade_out_ticks: default_cut_fade(),
            drift_ppm: 0.0,
            dsp: ClipAudioDsp::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransitionKind {
    CrossDissolve,
    DipToColor {
        rgba: [f32; 4],
    },
    Wipe {
        angle_deg: f32,
    },
    Slide {
        direction: String,
    },
    Zoom {
        #[serde(default = "default_zoom_scale")]
        scale_factor: f32,
        #[serde(default = "default_zoom_blur")]
        blur_strength: f32,
    },
    WhipPan {
        #[serde(default = "default_whip_dir")]
        direction: String,
        #[serde(default = "default_whip_blur")]
        blur_strength: f32,
    },
    LumaMatte {
        #[serde(default = "default_luma_softness")]
        softness: f32,
        #[serde(default)]
        invert: bool,
    },
}

fn default_zoom_scale() -> f32 {
    1.85
}
fn default_zoom_blur() -> f32 {
    0.45
}
fn default_whip_dir() -> String {
    "left".into()
}
fn default_whip_blur() -> f32 {
    0.65
}
fn default_luma_softness() -> f32 {
    0.18
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    pub duration_ticks: Tick,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WordAnchor {
    pub clip_id: String,
    pub word_id: String,
    #[serde(default)]
    pub offset_ticks: Tick,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    pub id: String,
    pub asset_id: String,
    pub timeline_start: Tick,
    pub duration: Tick,
    pub source_in: Tick,
    #[serde(default = "default_speed")]
    pub speed: Animatable<f64>,
    #[serde(default)]
    pub transform: Transform2D,
    #[serde(default)]
    pub blend_mode: BlendMode,
    #[serde(default)]
    pub fx_graph: EffectDag,
    #[serde(default)]
    pub audio: ClipAudioSpec,
    #[serde(default)]
    pub transition_in: Option<TransitionSpec>,
    #[serde(default)]
    pub transition_out: Option<TransitionSpec>,
    #[serde(default)]
    pub trigger_anchor: Option<WordAnchor>,
}

fn default_speed() -> Animatable<f64> {
    Animatable::Static(1.0)
}

impl Clip {
    pub fn timeline_end(&self) -> Tick {
        self.timeline_start.saturating_add(self.duration)
    }

    pub fn audio_start(&self) -> Tick {
        self.timeline_start
            .saturating_add(self.audio.audio_in_offset_ticks)
    }

    pub fn audio_end(&self) -> Tick {
        self.timeline_end()
            .saturating_add(self.audio.audio_out_offset_ticks)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub kind: TrackKind,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    pub id: String,
    pub tick: Tick,
    pub label: String,
    #[serde(default)]
    pub is_chapter: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SidechainDuckConfig {
    pub enabled: bool,
    pub source_bus: AudioBusId,
    pub depth_db: f32,
    pub lookahead_ms: u32,
    pub attack_ms: u32,
    pub release_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioBusSettings {
    pub gain_db: f32,
    pub muted: bool,
    #[serde(default)]
    pub voice_enhance: Option<String>,
    #[serde(default)]
    pub sidechain_duck: Option<SidechainDuckConfig>,
}

impl Default for AudioBusSettings {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            muted: false,
            voice_enhance: None,
            sidechain_duck: None,
        }
    }
}

fn default_master_eq_q() -> f32 {
    1.0
}
fn default_master_eq_kind() -> String {
    "peak".into()
}
fn default_master_profile() -> String {
    "podcast".into()
}
fn default_true_peak_ceiling() -> f32 {
    -1.0
}
fn default_stereo_width() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}

/// Parametric / shelving / notch band inside the non-destructive master mastering EQ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MasterEqBand {
    /// Center / corner frequency in Hz (`20.0..=20000.0`).
    pub freq_hz: f32,
    /// Gain in dB (`-12.0..=+12.0`, ignored for `"notch"`).
    pub gain_db: f32,
    /// Quality factor / slope (`0.3..=16.0`).
    #[serde(default = "default_master_eq_q")]
    pub q: f32,
    /// Filter topology: `"low_shelf"` | `"peak"` | `"high_shelf"` | `"notch"`.
    #[serde(default = "default_master_eq_kind")]
    pub kind: String,
}

/// Non-destructive Pro AI Master Bus DSP chain evaluated identically for live preview and MP4 export.
/// Defaults to `enabled: false` for 100% backwards compatibility with existing projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MasterBusDsp {
    /// Master chain active flag (`false` = bit-exact bypass).
    #[serde(default)]
    pub enabled: bool,
    /// Mastering profile id (`"youtube"`, `"podcast"`, `"broadcast_ebu"`, `"reels"`, `"cinema"`, `"music"`, `"custom"`).
    #[serde(default = "default_master_profile")]
    pub profile: String,
    /// Target EBU R128 Integrated Loudness in LUFS (`-24.0..=-10.0`).
    #[serde(default = "default_loudness_lufs")]
    pub target_lufs: f32,
    /// 4x-oversampled True-Peak ceiling in dBTP (`-3.0..=-0.1`).
    #[serde(default = "default_true_peak_ceiling")]
    pub ceiling_dbtp: f32,
    /// Sub-sonic 24 dB/oct Butterworth HPF cutoff in Hz (`0.0` = off, typical `28–35 Hz`).
    #[serde(default)]
    pub hpf_hz: f32,
    /// Mains hum notch fundamental in Hz (`0.0` = off, `50.0` or `60.0` Hz + 2nd/3rd harmonics).
    #[serde(default)]
    pub dehum_hz: f32,
    /// STFT spectral Wiener denoiser strength (`0.0..=1.0`, 0 MB VRAM).
    #[serde(default)]
    pub denoise_strength: f32,
    /// Program Auto-Leveler / Vocal Rider strength (`0.0..=1.0`).
    #[serde(default)]
    pub auto_leveler_strength: f32,
    /// AI-matched or user-edited multi-band parametric mastering EQ (up to 8 bands).
    #[serde(default)]
    pub eq_bands: Vec<MasterEqBand>,
    /// Phase-coherent 3-band Linkwitz-Riley LR4 multiband compressor enabled.
    #[serde(default)]
    pub multiband_enabled: bool,
    /// Multiband dynamics intensity (`0.0..=1.0`).
    #[serde(default)]
    pub multiband_amount: f32,
    /// Adaptive split-band 6.5 kHz de-esser strength (`0.0..=1.0`).
    #[serde(default)]
    pub deesser_strength: f32,
    /// Mid/Side stereo width (`0.0` = mono, `1.0` = neutral, `1.5` = wide).
    #[serde(default = "default_stereo_width")]
    pub stereo_width: f32,
    /// Bass Mono Maker crossover frequency in Hz (`0.0` = off, typical `120 Hz`).
    #[serde(default)]
    pub bass_mono_hz: f32,
    /// Subtle analog tape warmth / soft-clipping before limiter (`0.0..=1.0`).
    #[serde(default)]
    pub warmth: f32,
    /// Voice-Carve dynamic sidechain EQ on Music bus at 1–4 kHz when Voice speaks (`-12.0..=0.0` dB).
    #[serde(default)]
    pub voice_carve_db: f32,
    /// 2-Pass EBU R128 loudness matching + 4x-oversampled lookahead brickwall True-Peak limiter.
    #[serde(default = "default_true")]
    pub limiter_enabled: bool,
}

impl Default for MasterBusDsp {
    fn default() -> Self {
        Self {
            enabled: false,
            profile: default_master_profile(),
            target_lufs: default_loudness_lufs(),
            ceiling_dbtp: default_true_peak_ceiling(),
            hpf_hz: 0.0,
            dehum_hz: 0.0,
            denoise_strength: 0.0,
            auto_leveler_strength: 0.0,
            eq_bands: Vec::new(),
            multiband_enabled: false,
            multiband_amount: 0.0,
            deesser_strength: 0.0,
            stereo_width: default_stereo_width(),
            bass_mono_hz: 0.0,
            warmth: 0.0,
            voice_carve_db: 0.0,
            limiter_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectDocument {
    pub schema_version: String,
    pub project_id: Uuid,
    pub name: String,
    pub revision_id: u64,
    pub timebase_ticks_per_sec: Tick,
    pub canvas: CanvasSpec,
    #[serde(default)]
    pub brand_kit: BrandKit,
    #[serde(default)]
    pub assets: IndexMap<String, AssetRecord>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub audio_buses: IndexMap<AudioBusId, AudioBusSettings>,
    #[serde(default)]
    pub master_audio: MasterBusDsp,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub i18n_strings: IndexMap<String, IndexMap<String, String>>,
}

impl ProjectDocument {
    pub fn new(name: impl Into<String>, canvas: CanvasSpec) -> Self {
        let mut audio_buses = IndexMap::new();
        audio_buses.insert(AudioBusId::Voice, AudioBusSettings::default());
        audio_buses.insert(AudioBusId::Screencast, AudioBusSettings::default());
        audio_buses.insert(
            AudioBusId::Music,
            AudioBusSettings {
                gain_db: -6.0,
                muted: false,
                voice_enhance: None,
                sidechain_duck: Some(SidechainDuckConfig {
                    enabled: true,
                    source_bus: AudioBusId::Voice,
                    depth_db: -16.0,
                    lookahead_ms: 120,
                    attack_ms: 40,
                    release_ms: 250,
                }),
            },
        );
        audio_buses.insert(AudioBusId::Sfx, AudioBusSettings::default());
        audio_buses.insert(AudioBusId::Ambience, AudioBusSettings::default());

        Self {
            schema_version: IR_SCHEMA_VERSION.into(),
            project_id: Uuid::new_v4(),
            name: name.into(),
            revision_id: 0,
            timebase_ticks_per_sec: TICKS_PER_SEC,
            canvas,
            brand_kit: BrandKit::default(),
            assets: IndexMap::new(),
            tracks: Vec::new(),
            audio_buses,
            master_audio: MasterBusDsp::default(),
            markers: Vec::new(),
            i18n_strings: IndexMap::new(),
        }
    }

    /// Total timeline duration across all video and audio clip extents.
    pub fn total_duration_ticks(&self) -> Tick {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.timeline_end().max(c.audio_end()))
            .max()
            .unwrap_or(0)
    }

    /// Generate a compact LLM-friendly summary (avoids dumping massive keyframe arrays).
    pub fn compact_summary(&self) -> serde_json::Value {
        let tracks_summary: Vec<serde_json::Value> = self
            .tracks
            .iter()
            .map(|t| {
                serde_json::json!({
                    "id": t.id,
                    "name": t.name,
                    "kind": t.kind,
                    "muted": t.muted,
                    "clip_count": t.clips.len(),
                    "clips": t.clips.iter().map(|c| serde_json::json!({
                        "id": c.id,
                        "asset_id": c.asset_id,
                        "start_sec": crate::time::ticks_to_seconds(c.timeline_start),
                        "duration_sec": crate::time::ticks_to_seconds(c.duration),
                        "fx_nodes": c.fx_graph.nodes.len(),
                        "j_cut_ms": c.audio.audio_in_offset_ticks / TICKS_PER_MS,
                        "l_cut_ms": c.audio.audio_out_offset_ticks / TICKS_PER_MS,
                    })).collect::<Vec<_>>()
                })
            })
            .collect();

        serde_json::json!({
            "project_id": self.project_id,
            "name": self.name,
            "revision_id": self.revision_id,
            "resolution": [self.canvas.width, self.canvas.height],
            "fps": [self.canvas.fps.num, self.canvas.fps.den],
            "duration_ticks": self.total_duration_ticks(),
            "duration_sec": crate::time::ticks_to_seconds(self.total_duration_ticks()),
            "asset_count": self.assets.len(),
            "tracks": tracks_summary,
            "markers": self.markers.len(),
        })
    }

    /// Export JSON Schema for `ProjectDocument` (used by MCP tools and external validators).
    pub fn json_schema() -> serde_json::Value {
        let schema = schemars::schema_for!(ProjectDocument);
        serde_json::to_value(schema).expect("schema serialization cannot fail")
    }
}
