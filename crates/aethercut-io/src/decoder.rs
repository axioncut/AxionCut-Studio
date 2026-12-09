//! LRU-bounded Frame Decoder Pool (max 4 open video decoders on 16 GB RAM)
//! with VFR-PTS Nearest-Previous-PTS Hold lookup and Audio f32 PCM decoding.

use crate::probe::{IoError, ensure_ffmpeg_init};
use crate::vfr_index::FrameIndexStore;
use aethercut_ir::{Tick, rational_pts_to_ticks};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::software::scaling::{Context as SwsContext, Flags as SwsFlags};
use lru::LruCache;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

/// Decoded video frame in tightly packed RGBA8 (`width * height * 4` bytes).
#[derive(Debug, Clone)]
pub struct DecodedVideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts_tick: Tick,
    pub rgba: Vec<u8>,
}

/// Decoded interleaved stereo/multi-channel 32-bit float PCM buffer.
#[derive(Debug, Clone)]
pub struct DecodedAudioBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved `f32` samples (`frames * channels`).
    pub samples: Vec<f32>,
}

struct OpenVideoDecoder {
    path: PathBuf,
    ictx: ffmpeg_next::format::context::Input,
    video_stream_idx: usize,
    time_base: (i32, i32),
    decoder: ffmpeg_next::decoder::Video,
    scaler: Option<SwsContext>,
    last_frame: Option<DecodedVideoFrame>,
    at_eof: bool,
}

impl OpenVideoDecoder {
    fn open(path: &Path) -> Result<Self, IoError> {
        ensure_ffmpeg_init();
        let ictx = ffmpeg_next::format::input(path)?;
        let stream = ictx
            .streams()
            .best(ffmpeg_next::media::Type::Video)
            .ok_or_else(|| IoError::NoVideoStream(path.display().to_string()))?;
        let video_stream_idx = stream.index();
        let tb = stream.time_base();
        let time_base = (tb.numerator(), tb.denominator());
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(stream.parameters())?;
        let decoder = ctx.decoder().video()?;
        Ok(Self {
            path: path.to_path_buf(),
            ictx,
            video_stream_idx,
            time_base,
            decoder,
            scaler: None,
            last_frame: None,
            at_eof: false,
        })
    }

    fn decode_at(&mut self, target_pts_tick: Tick, seek_keyframe_tick: Tick) -> Result<DecodedVideoFrame, IoError> {
        // Fast path: already holding exact requested frame (common for VFR holds!)
        if let Some(ref last) = self.last_frame
            && last.pts_tick == target_pts_tick {
                return Ok(last.clone());
            }

        // Decide whether we can decode forward sequentially or must seek back to keyframe.
        // Always seek + flush if the decoder previously drained at EOF!
        let need_seek = self.at_eof
            || match &self.last_frame {
                Some(last) => {
                    // Seek if target is earlier than current OR jumps past a newer keyframe
                    target_pts_tick < last.pts_tick || seek_keyframe_tick > last.pts_tick
                }
                None => seek_keyframe_tick > 0,
            };

        if need_seek {
            // Convert seek_keyframe_tick -> AV_TIME_BASE (microseconds) for ictx.seek
            let seek_us = aethercut_ir::ticks_to_micros(seek_keyframe_tick).max(0);
            let _ = self.ictx.seek(seek_us, ..seek_us.saturating_add(1));
            self.decoder.flush();
            self.last_frame = None;
            self.at_eof = false;
        }

        let mut decoded = ffmpeg_next::util::frame::video::Video::empty();
        let mut best_raw = ffmpeg_next::util::frame::video::Video::empty();
        let mut best_raw_pts: Option<Tick> = None;
        let mut reached_target = false;

        for (stream, packet) in self.ictx.packets() {
            if stream.index() != self.video_stream_idx {
                continue;
            }
            if self.decoder.send_packet(&packet).is_err() {
                continue;
            }
            while self.decoder.receive_frame(&mut decoded).is_ok() {
                let raw_pts = decoded.pts().or_else(|| decoded.timestamp()).unwrap_or(0);
                let pts_tick =
                    rational_pts_to_ticks(raw_pts, self.time_base.0, self.time_base.1).unwrap_or(0);
                let reached = pts_tick >= target_pts_tick;
                if pts_tick <= target_pts_tick || (best_raw_pts.is_none() && self.last_frame.is_none()) {
                    // Zero-copy swap: skip RGBA scaling for intermediate seek frames!
                    std::mem::swap(&mut best_raw, &mut decoded);
                    best_raw_pts = Some(pts_tick);
                }
                if reached {
                    reached_target = true;
                    break;
                }
            }
            if reached_target {
                break;
            }
        }
        if reached_target {
            if let Some(pts) = best_raw_pts {
                let frame = convert_frame_to_rgba(&mut self.scaler, &best_raw, pts)?;
                self.last_frame = Some(frame.clone());
                return Ok(frame);
            }
            if let Some(f) = self.last_frame.clone() {
                return Ok(f);
            }
        }

        // Flush remaining delayed frames at EOF
        self.at_eof = true;
        let _ = self.decoder.send_eof();
        while self.decoder.receive_frame(&mut decoded).is_ok() {
            let raw_pts = decoded.pts().or_else(|| decoded.timestamp()).unwrap_or(0);
            let pts_tick =
                rational_pts_to_ticks(raw_pts, self.time_base.0, self.time_base.1).unwrap_or(0);
            if pts_tick <= target_pts_tick || (best_raw_pts.is_none() && self.last_frame.is_none()) {
                std::mem::swap(&mut best_raw, &mut decoded);
                best_raw_pts = Some(pts_tick);
            }
        }

        if let Some(pts) = best_raw_pts {
            let frame = convert_frame_to_rgba(&mut self.scaler, &best_raw, pts)?;
            self.last_frame = Some(frame.clone());
            Ok(frame)
        } else if let Some(f) = self.last_frame.clone() {
            Ok(f)
        } else {
            Err(IoError::NoVideoStream(self.path.display().to_string()))
        }
    }
}

fn convert_frame_to_rgba(
    scaler_slot: &mut Option<SwsContext>,
    src: &ffmpeg_next::util::frame::video::Video,
    pts_tick: Tick,
) -> Result<DecodedVideoFrame, IoError> {
    let w = src.width();
    let h = src.height();
    let src_fmt = src.format();

    let scaler = match scaler_slot {
        Some(s) if s.input().format == src_fmt && s.input().width == w && s.input().height == h => s,
        slot => {
            let s = SwsContext::get(src_fmt, w, h, Pixel::RGBA, w, h, SwsFlags::BILINEAR)?;
            slot.insert(s)
        }
    };

    let mut rgba_frame = ffmpeg_next::util::frame::video::Video::empty();
    scaler.run(src, &mut rgba_frame)?;

    let stride = rgba_frame.stride(0);
    let row_bytes = (w as usize) * 4;
    let data = rgba_frame.data(0);
    let mut tightly_packed = vec![0u8; row_bytes * (h as usize)];
    for y in 0..(h as usize) {
        let src_off = y * stride;
        let dst_off = y * row_bytes;
        tightly_packed[dst_off..dst_off + row_bytes]
            .copy_from_slice(&data[src_off..src_off + row_bytes]);
    }

    Ok(DecodedVideoFrame {
        width: w,
        height: h,
        pts_tick,
        rgba: tightly_packed,
    })
}

/// Bounded LRU decoder pool (default max 4 open video decoders to protect 16 GB RAM budget)
/// plus a lightweight still-image cache (for PDF slides / PNG overlays without VFR frame indices).
pub struct DecoderPool {
    cache: LruCache<String, OpenVideoDecoder>,
    still_cache: LruCache<String, DecodedVideoFrame>,
}

// SAFETY: `OpenVideoDecoder` (wrapping FFmpeg's `AVFormatContext`/`AVCodecContext`/`SwsContext`)
// is only accessed through `&mut self` (typically inside a `Mutex<DecoderPool>`), never
// concurrently across threads, and FFmpeg contexts have no thread-local affinity once locked.
unsafe impl Send for DecoderPool {}

impl DecoderPool {
    pub fn new(max_open: usize) -> Self {
        let cap = NonZeroUsize::new(max_open.max(1)).unwrap();
        let still_cap = NonZeroUsize::new(64).unwrap();
        Self {
            cache: LruCache::new(cap),
            still_cache: LruCache::new(still_cap),
        }
    }

    fn is_still_image(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
                )
            })
            .unwrap_or(false)
    }

    fn decode_png_still(path: &Path) -> Result<DecodedVideoFrame, IoError> {
        let file = std::fs::File::open(path)?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| IoError::NoVideoStream(format!("PNG read failed: {e}")))?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| IoError::NoVideoStream(format!("PNG decode failed: {e}")))?;
        let bytes = &buf[..info.buffer_size()];
        let w = info.width;
        let h = info.height;
        let rgba = match info.color_type {
            png::ColorType::Rgba => bytes.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((w * h * 4) as usize);
                for px in bytes.as_chunks::<3>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((w * h * 4) as usize);
                for &g in bytes {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((w * h * 4) as usize);
                for px in bytes.as_chunks::<2>().0 {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            _ => {
                return Err(IoError::NoVideoStream(format!(
                    "unsupported PNG color type: {:?}",
                    info.color_type
                )));
            }
        };
        Ok(DecodedVideoFrame {
            width: w,
            height: h,
            pts_tick: 0,
            rgba,
        })
    }

    /// Decode the exact frame held at `target_tick` using the mandatory VFR-PTS SQLite index,
    /// or return the cached RGBA frame for still-image assets (slides, graphics, logos).
    pub fn decode_video_at(
        &mut self,
        path: impl AsRef<Path>,
        asset_hash: &str,
        video_stream_idx: i32,
        target_tick: Tick,
        index_store: &FrameIndexStore,
    ) -> Result<DecodedVideoFrame, IoError> {
        let path_ref = path.as_ref();
        if Self::is_still_image(path_ref) {
            if let Some(frame) = self.still_cache.get(asset_hash) {
                return Ok(frame.clone());
            }
            let is_png = path_ref
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false);
            let frame = if is_png {
                Self::decode_png_still(path_ref)?
            } else {
                let mut dec = OpenVideoDecoder::open(path_ref)?;
                dec.decode_at(0, 0)?
            };
            self.still_cache.put(asset_hash.to_string(), frame.clone());
            return Ok(frame);
        }

        let lookup =
            index_store.lookup_nearest_previous(asset_hash, video_stream_idx, target_tick)?;
        if !self.cache.contains(asset_hash) {
            let dec = OpenVideoDecoder::open(path_ref)?;
            self.cache.put(asset_hash.to_string(), dec);
        }
        let dec = self.cache.get_mut(asset_hash).unwrap();
        dec.decode_at(lookup.target.pts_tick, lookup.seek_keyframe.pts_tick)
    }
}

/// Decode the complete audio stream of a media file as interleaved `f32` PCM
/// at its native sample rate (down/up-mixed to stereo if requested, or native channels).
pub fn decode_audio_pcm_f32(path: impl AsRef<Path>) -> Result<DecodedAudioBuffer, IoError> {
    ensure_ffmpeg_init();
    let path = path.as_ref();
    let mut ictx = ffmpeg_next::format::input(path)?;
    let stream = ictx
        .streams()
        .best(ffmpeg_next::media::Type::Audio)
        .ok_or_else(|| IoError::NoAudioStream(path.display().to_string()))?;
    let audio_stream_idx = stream.index();
    let ctx = ffmpeg_next::codec::context::Context::from_parameters(stream.parameters())?;
    let mut decoder = ctx.decoder().audio()?;

    let in_rate = decoder.rate();
    let in_layout = if decoder.channel_layout().is_empty() {
        ffmpeg_next::ChannelLayout::default(decoder.channels().max(1) as i32)
    } else {
        decoder.channel_layout()
    };
    let out_layout = ffmpeg_next::ChannelLayout::STEREO;
    let out_fmt = ffmpeg_next::format::Sample::F32(ffmpeg_next::format::sample::Type::Packed);

    let mut resampler = ffmpeg_next::software::resampling::Context::get(
        decoder.format(),
        in_layout,
        in_rate,
        out_fmt,
        out_layout,
        in_rate,
    )?;

    let mut samples: Vec<f32> = Vec::new();
    let mut decoded = ffmpeg_next::util::frame::audio::Audio::empty();
    let mut converted = ffmpeg_next::util::frame::audio::Audio::empty();

    let drain_converted = |conv: &ffmpeg_next::util::frame::audio::Audio, out: &mut Vec<f32>| {
        let n_frames = conv.samples();
        if n_frames == 0 {
            return;
        }
        let n_floats = n_frames * 2; // packed stereo f32
        let raw = conv.data(0);
        let byte_len = (n_floats * 4).min(raw.len());
        for chunk in raw[..byte_len].as_chunks::<4>().0 {
            out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
    };

    for (st, packet) in ictx.packets() {
        if st.index() != audio_stream_idx {
            continue;
        }
        if decoder.send_packet(&packet).is_err() {
            continue;
        }
        while decoder.receive_frame(&mut decoded).is_ok() {
            if decoded.channel_layout().is_empty() {
                decoded.set_channel_layout(in_layout);
            }
            if decoded.rate() == 0 {
                decoded.set_rate(in_rate);
            }
            resampler.run(&decoded, &mut converted)?;
            drain_converted(&converted, &mut samples);
        }
    }
    let _ = decoder.send_eof();
    while decoder.receive_frame(&mut decoded).is_ok() {
        if decoded.channel_layout().is_empty() {
            decoded.set_channel_layout(in_layout);
        }
        if decoded.rate() == 0 {
            decoded.set_rate(in_rate);
        }
        resampler.run(&decoded, &mut converted)?;
        drain_converted(&converted, &mut samples);
    }
    while let Ok(Some(_)) = resampler.flush(&mut converted) {
        drain_converted(&converted, &mut samples);
    }

    Ok(DecodedAudioBuffer {
        sample_rate: in_rate,
        channels: 2,
        samples,
    })
}
