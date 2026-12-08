//! Media probing, SHA-256 content hashing, and packet-level VFR indexing (no decoding).

use crate::vfr_index::{FrameIndexEntry, FrameIndexStore, IndexError, VfrAnalysis, analyze_vfr};
use aethercut_ir::{
    AssetKind, AssetRecord, ColorBranch, FrameRate, Tick, micros_to_ticks, rational_pts_to_ticks,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Once;
use thiserror::Error;

static FFMPEG_INIT: Once = Once::new();

/// Initialize FFmpeg libraries once per process.
pub fn ensure_ffmpeg_init() {
    FFMPEG_INIT.call_once(|| {
        let _ = ffmpeg_next::init();
        ffmpeg_next::log::set_level(ffmpeg_next::log::Level::Error);
    });
}

#[derive(Debug, Error)]
pub enum IoError {
    #[error("FFmpeg error: {0}")]
    Ffmpeg(#[from] ffmpeg_next::Error),
    #[error("frame index error: {0}")]
    Index(#[from] IndexError),
    #[error("I/O error: {0}")]
    StdIo(#[from] std::io::Error),
    #[error("no video stream found in '{0}'")]
    NoVideoStream(String),
    #[error("no audio stream found in '{0}'")]
    NoAudioStream(String),
    #[error("encoder initialization failed: {0}")]
    EncoderInit(String),
    #[error("invalid argument: {0}")]
    InvalidArg(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoColorInfo {
    pub primaries: String,
    pub transfer: String,
    pub space: String,
    pub is_full_range: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbedMedia {
    pub asset: AssetRecord,
    pub video_stream_idx: Option<i32>,
    pub audio_stream_idx: Option<i32>,
    pub color_info: Option<VideoColorInfo>,
    pub vfr_analysis: Option<VfrAnalysis>,
}

/// Compute streaming SHA-256 hex digest of a media file (256 KiB chunks).
pub fn sha256_file(path: impl AsRef<Path>) -> Result<String, IoError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Probe a media file, scan its video packets without decoding, and store its VFR-PTS index.
pub fn probe_and_index(
    path: impl AsRef<Path>,
    asset_id: impl Into<String>,
    color_branch: ColorBranch,
    index_store: &mut FrameIndexStore,
) -> Result<ProbedMedia, IoError> {
    ensure_ffmpeg_init();
    let path = path.as_ref();
    let sha256 = sha256_file(path)?;

    let mut ictx = ffmpeg_next::format::input(path)?;

    let video_stream = ictx.streams().best(ffmpeg_next::media::Type::Video);
    let audio_stream = ictx.streams().best(ffmpeg_next::media::Type::Audio);

    let video_stream_idx = video_stream.as_ref().map(|s| s.index() as i32);
    let audio_stream_idx = audio_stream.as_ref().map(|s| s.index() as i32);

    let mut width = None;
    let mut height = None;
    let mut fps = None;
    let mut color_info = None;
    let mut video_tb = (1i32, 1000i32);

    if let Some(vs) = &video_stream {
        let tb = vs.time_base();
        video_tb = (tb.numerator(), tb.denominator());
        let avg = vs.avg_frame_rate();
        if avg.numerator() > 0 && avg.denominator() > 0 {
            fps = FrameRate::new(avg.numerator() as u32, avg.denominator() as u32).ok();
        }
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(vs.parameters())?;
        if let Ok(dec) = ctx.decoder().video() {
            width = Some(dec.width());
            height = Some(dec.height());
            color_info = Some(VideoColorInfo {
                primaries: format!("{:?}", dec.color_primaries()),
                transfer: format!("{:?}", dec.color_transfer_characteristic()),
                space: format!("{:?}", dec.color_space()),
                is_full_range: matches!(dec.color_range(), ffmpeg_next::util::color::Range::JPEG),
            });
        }
    }

    let mut audio_sample_rate = None;
    let mut audio_channels = None;
    if let Some(aus) = &audio_stream {
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(aus.parameters())?;
        if let Ok(dec) = ctx.decoder().audio() {
            audio_sample_rate = Some(dec.rate());
            audio_channels = Some(dec.channels());
        }
    }

    // Container duration in AV_TIME_BASE (microseconds) -> exact ticks
    let container_dur_us = ictx.duration();
    let mut duration_ticks: Tick = if container_dur_us > 0 {
        micros_to_ticks(container_dur_us).unwrap_or(0)
    } else {
        0
    };

    // Mandatory VFR packet scan (no decoding!)
    let mut vfr_analysis = None;
    let mut is_vfr = false;
    if let Some(v_idx) = video_stream_idx {
        let mut entries: Vec<FrameIndexEntry> = Vec::new();
        let mut pkt_idx: i64 = 0;
        let mut max_pts_tick: Tick = 0;
        for (stream, packet) in ictx.packets() {
            if stream.index() as i32 != v_idx {
                continue;
            }
            let raw_pts = packet.pts().or_else(|| packet.dts()).unwrap_or(0);
            let raw_dts = packet.dts().unwrap_or(raw_pts);
            let pts_tick = rational_pts_to_ticks(raw_pts, video_tb.0, video_tb.1).unwrap_or(0);
            let dts_tick = rational_pts_to_ticks(raw_dts, video_tb.0, video_tb.1).unwrap_or(0);
            if pts_tick > max_pts_tick {
                max_pts_tick = pts_tick;
            }
            entries.push(FrameIndexEntry {
                packet_idx: pkt_idx,
                pts_tick,
                dts_tick,
                is_keyframe: packet.is_key(),
            });
            pkt_idx += 1;
        }
        let analysis = analyze_vfr(&entries);
        is_vfr = analysis.is_vfr;
        if duration_ticks == 0 && max_pts_tick > 0 {
            duration_ticks = max_pts_tick + analysis.median_delta_ticks;
        }
        index_store.store_entries(&sha256, v_idx, &entries)?;
        vfr_analysis = Some(analysis);
    }

    let is_still_image = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
            )
        })
        .unwrap_or(false);

    let kind = if is_still_image {
        AssetKind::Image
    } else if video_stream_idx.is_some() {
        AssetKind::Video
    } else {
        AssetKind::Audio
    };

    if is_still_image && duration_ticks < aethercut_ir::TICKS_PER_SEC {
        duration_ticks = 5 * aethercut_ir::TICKS_PER_SEC;
    }

    let asset = AssetRecord {
        id: asset_id.into(),
        path: path.to_string_lossy().into_owned(),
        sha256,
        kind,
        color_branch,
        duration_ticks,
        width,
        height,
        fps,
        is_vfr,
        audio_sample_rate,
        audio_channels,
    };

    Ok(ProbedMedia {
        asset,
        video_stream_idx,
        audio_stream_idx,
        color_info,
        vfr_analysis,
    })
}
