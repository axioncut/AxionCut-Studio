//! Hardware-first LGPL Video+Audio MP4 Exporter with Runtime Encoder Probe
//! (`h264_nvenc` -> `h264_mf` -> `libopenh264` -> `mpeg4`;
//!  `aac_mf` -> `aac` fast) and mandatory Rec.709 (`1-1-1` / TV-range) color tags.

use crate::probe::{IoError, ensure_ffmpeg_init};
use aethercut_ir::FrameRate;
use ffmpeg_next::format::Pixel;
use ffmpeg_next::software::scaling::{Context as SwsContext, Flags as SwsFlags};
use ffmpeg_next::util::color::{Primaries, Range, Space, TransferCharacteristic};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportConfig {
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub video_bitrate: usize,
    pub audio_sample_rate: u32,
    pub audio_bitrate: usize,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: FrameRate::FPS_30,
            video_bitrate: 8_000_000,
            audio_sample_rate: 48_000,
            audio_bitrate: 192_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectedEncoders {
    pub video_encoder: String,
    pub audio_encoder: String,
}

/// Probe which H.264/video and AAC/audio encoders actually open on the current driver/OS.
/// Crucial on Windows where FFmpeg 9.1 `h264_nvenc` requires driver >= 610 while `h264_mf`
/// succeeds immediately via Windows Media Foundation hardware encoding.
pub fn probe_available_encoders(width: u32, height: u32, fps: FrameRate) -> Result<SelectedEncoders, IoError> {
    ensure_ffmpeg_init();

    #[cfg(target_os = "macos")]
    let v_candidates = ["h264_videotoolbox", "libopenh264", "mpeg4"];
    #[cfg(not(target_os = "macos"))]
    let v_candidates = ["h264_nvenc", "h264_mf", "h264_videotoolbox", "libopenh264", "mpeg4"];
    let mut chosen_v = None;
    for name in v_candidates {
        if let Some(codec) = ffmpeg_next::encoder::find_by_name(name) {
            let ctx = ffmpeg_next::codec::context::Context::new_with_codec(codec);
            if let Ok(mut v) = ctx.encoder().video() {
                v.set_width(width);
                v.set_height(height);
                v.set_format(Pixel::YUV420P);
                v.set_time_base(ffmpeg_next::Rational::new(fps.den as i32, fps.num as i32));
                v.set_frame_rate(Some(ffmpeg_next::Rational::new(fps.num as i32, fps.den as i32)));
                v.set_bit_rate(4_000_000);
                if v.open_as(codec).is_ok() {
                    chosen_v = Some(name.to_string());
                    break;
                }
            }
        }
    }
    let video_encoder = chosen_v
        .ok_or_else(|| IoError::EncoderInit("no working video encoder found".into()))?;

    #[cfg(target_os = "macos")]
    let a_candidates = ["aac_at", "aac"];
    #[cfg(not(target_os = "macos"))]
    let a_candidates = ["aac_mf", "aac_at", "aac"];
    let mut chosen_a = None;
    for name in a_candidates {
        if let Some(codec) = ffmpeg_next::encoder::find_by_name(name) {
            let ctx = ffmpeg_next::codec::context::Context::new_with_codec(codec);
            if let Ok(mut a) = ctx.encoder().audio() {
                a.set_rate(48_000);
                a.set_channel_layout(ffmpeg_next::ChannelLayout::STEREO);
                a.set_format(pick_audio_sample_fmt(codec));
                a.set_bit_rate(192_000);
                a.set_time_base(ffmpeg_next::Rational::new(1, 48_000));
                let mut opts = ffmpeg_next::Dictionary::new();
                if name == "aac" {
                    opts.set("aac_coder", "fast");
                }
                if a.open_as_with(codec, opts).is_ok() {
                    chosen_a = Some(name.to_string());
                    break;
                }
            }
        }
    }
    let audio_encoder = chosen_a
        .ok_or_else(|| IoError::EncoderInit("no working audio encoder found".into()))?;

    Ok(SelectedEncoders {
        video_encoder,
        audio_encoder,
    })
}

fn pick_audio_sample_fmt(codec: ffmpeg_next::Codec) -> ffmpeg_next::format::Sample {
    if let Ok(ac) = codec.audio()
        && let Some(mut fmts) = ac.formats()
            && let Some(first) = fmts.next() {
                return first;
            }
    ffmpeg_next::format::Sample::F32(ffmpeg_next::format::sample::Type::Planar)
}

/// Muxed MP4 exporter accepting RGBA8 frames + interleaved 48 kHz stereo `f32` audio.
pub struct Mp4Exporter {
    octx: ffmpeg_next::format::context::Output,
    v_stream_idx: usize,
    a_stream_idx: usize,
    v_encoder: ffmpeg_next::encoder::Video,
    a_encoder: ffmpeg_next::encoder::Audio,
    v_scaler: SwsContext,
    a_resampler: ffmpeg_next::software::resampling::Context,
    a_sample_fmt: ffmpeg_next::format::Sample,
    a_frame_size: usize,
    a_pending_stereo: Vec<f32>,
    a_pts_samples: i64,
    v_frame_idx: i64,
    width: u32,
    height: u32,
    sample_rate: u32,
    pub selected_encoders: SelectedEncoders,
}

impl Mp4Exporter {
    pub fn create(path: impl AsRef<Path>, cfg: &ExportConfig) -> Result<Self, IoError> {
        ensure_ffmpeg_init();
        let selected = probe_available_encoders(cfg.width, cfg.height, cfg.fps)?;

        if let Some(parent) = path.as_ref().parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }

        let mut octx = ffmpeg_next::format::output(path.as_ref())?;
        let global_header = octx
            .format()
            .flags()
            .contains(ffmpeg_next::format::Flags::GLOBAL_HEADER);

        // --- Video stream ---
        let v_codec = ffmpeg_next::encoder::find_by_name(&selected.video_encoder)
            .ok_or_else(|| IoError::EncoderInit(selected.video_encoder.clone()))?;
        let v_stream_idx;
        let v_encoder;
        {
            let mut v_stream = octx.add_stream(v_codec)?;
            v_stream_idx = v_stream.index();
            let v_tb = ffmpeg_next::Rational::new(cfg.fps.den as i32, cfg.fps.num as i32);
            v_stream.set_time_base(v_tb);

            let ctx = ffmpeg_next::codec::context::Context::new_with_codec(v_codec);
            let mut enc = ctx.encoder().video()?;
            enc.set_width(cfg.width);
            enc.set_height(cfg.height);
            enc.set_format(Pixel::YUV420P);
            enc.set_time_base(v_tb);
            enc.set_frame_rate(Some(ffmpeg_next::Rational::new(
                cfg.fps.num as i32,
                cfg.fps.den as i32,
            )));
            enc.set_bit_rate(cfg.video_bitrate);
            enc.set_gop((cfg.fps.as_f64().round() as u32).max(1) * 2);
            // Mandatory Rec.709 color signaling (1-1-1 / TV range) to prevent QuickTime gamma washout!
            enc.set_color_primaries(Primaries::BT709);
            enc.set_color_transfer_characteristic(TransferCharacteristic::BT709);
            enc.set_colorspace(Space::BT709);
            enc.set_color_range(Range::MPEG);
            if global_header {
                enc.set_flags(ffmpeg_next::codec::Flags::GLOBAL_HEADER);
            }
            let opened = enc.open_as(v_codec)?;
            v_stream.set_parameters(&opened);
            v_encoder = opened;
        }

        // --- Audio stream ---
        let a_codec = ffmpeg_next::encoder::find_by_name(&selected.audio_encoder)
            .ok_or_else(|| IoError::EncoderInit(selected.audio_encoder.clone()))?;
        let a_sample_fmt = pick_audio_sample_fmt(a_codec);
        let a_stream_idx;
        let a_encoder;
        {
            let mut a_stream = octx.add_stream(a_codec)?;
            a_stream_idx = a_stream.index();
            let a_tb = ffmpeg_next::Rational::new(1, cfg.audio_sample_rate as i32);
            a_stream.set_time_base(a_tb);

            let ctx = ffmpeg_next::codec::context::Context::new_with_codec(a_codec);
            let mut enc = ctx.encoder().audio()?;
            enc.set_rate(cfg.audio_sample_rate as i32);
            enc.set_channel_layout(ffmpeg_next::ChannelLayout::STEREO);
            enc.set_format(a_sample_fmt);
            enc.set_bit_rate(cfg.audio_bitrate);
            enc.set_time_base(a_tb);
            if global_header {
                enc.set_flags(ffmpeg_next::codec::Flags::GLOBAL_HEADER);
            }
            let mut opts = ffmpeg_next::Dictionary::new();
            if selected.audio_encoder == "aac" {
                opts.set("aac_coder", "fast");
            }
            let opened = enc.open_as_with(a_codec, opts)?;
            a_stream.set_parameters(&opened);
            a_encoder = opened;
        }

        let mut mux_opts = ffmpeg_next::Dictionary::new();
        mux_opts.set("movflags", "+faststart");
        octx.write_header_with(mux_opts)?;

        let mut v_scaler = SwsContext::get(
            Pixel::RGBA,
            cfg.width,
            cfg.height,
            Pixel::YUV420P,
            cfg.width,
            cfg.height,
            SwsFlags::BILINEAR,
        )?;
        // Enforce Rec.709 (BT.709) matrix & MPEG TV-range output to match stream/frame 1-1-1 tags!
        unsafe {
            let coeffs_709 = ffmpeg_next::ffi::sws_getCoefficients(ffmpeg_next::ffi::SWS_CS_ITU709);
            ffmpeg_next::ffi::sws_setColorspaceDetails(
                v_scaler.as_mut_ptr(),
                coeffs_709,
                1, // srcRange = 1 (RGBA full range 0..255)
                coeffs_709,
                0, // dstRange = 0 (YUV420P TV/MPEG range 16..235)
                0,
                1 << 16,
                1 << 16,
            );
        }

        let a_resampler = ffmpeg_next::software::resampling::Context::get(
            ffmpeg_next::format::Sample::F32(ffmpeg_next::format::sample::Type::Packed),
            ffmpeg_next::ChannelLayout::STEREO,
            cfg.audio_sample_rate,
            a_sample_fmt,
            ffmpeg_next::ChannelLayout::STEREO,
            cfg.audio_sample_rate,
        )?;

        let a_frame_size = (a_encoder.frame_size() as usize).max(1024);

        Ok(Self {
            octx,
            v_stream_idx,
            a_stream_idx,
            v_encoder,
            a_encoder,
            v_scaler,
            a_resampler,
            a_sample_fmt,
            a_frame_size,
            a_pending_stereo: Vec::new(),
            a_pts_samples: 0,
            v_frame_idx: 0,
            width: cfg.width,
            height: cfg.height,
            sample_rate: cfg.audio_sample_rate,
            selected_encoders: selected,
        })
    }

    /// Encode one tightly packed RGBA8 frame (`width * height * 4` bytes).
    pub fn write_video_rgba8(&mut self, rgba: &[u8]) -> Result<(), IoError> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if rgba.len() != expected {
            return Err(IoError::InvalidArg(format!(
                "expected {expected} RGBA bytes, got {}",
                rgba.len()
            )));
        }

        let mut src = ffmpeg_next::util::frame::video::Video::new(
            Pixel::RGBA,
            self.width,
            self.height,
        );
        let stride = src.stride(0);
        let row_bytes = (self.width as usize) * 4;
        let dst = src.data_mut(0);
        for y in 0..(self.height as usize) {
            let s_off = y * row_bytes;
            let d_off = y * stride;
            dst[d_off..d_off + row_bytes].copy_from_slice(&rgba[s_off..s_off + row_bytes]);
        }

        let mut yuv = ffmpeg_next::util::frame::video::Video::empty();
        self.v_scaler.run(&src, &mut yuv)?;
        yuv.set_pts(Some(self.v_frame_idx));
        yuv.set_color_range(Range::MPEG);
        yuv.set_color_space(Space::BT709);
        yuv.set_color_primaries(Primaries::BT709);
        yuv.set_color_transfer_characteristic(TransferCharacteristic::BT709);
        self.v_frame_idx += 1;

        self.v_encoder.send_frame(&yuv)?;
        self.drain_video_packets()?;
        Ok(())
    }

    /// Append interleaved stereo `f32` samples at `audio_sample_rate`.
    pub fn write_audio_stereo_f32(&mut self, interleaved: &[f32]) -> Result<(), IoError> {
        self.a_pending_stereo.extend_from_slice(interleaved);
        let needed_floats = self.a_frame_size * 2;
        while self.a_pending_stereo.len() >= needed_floats {
            let chunk: Vec<f32> = self.a_pending_stereo.drain(..needed_floats).collect();
            self.encode_audio_chunk(&chunk)?;
        }
        Ok(())
    }

    fn encode_audio_chunk(&mut self, stereo_f32: &[f32]) -> Result<(), IoError> {
        let n_samples = stereo_f32.len() / 2;
        if n_samples == 0 {
            return Ok(());
        }
        let mut src = ffmpeg_next::util::frame::audio::Audio::new(
            ffmpeg_next::format::Sample::F32(ffmpeg_next::format::sample::Type::Packed),
            n_samples,
            ffmpeg_next::ChannelLayout::STEREO,
        );
        src.set_rate(self.sample_rate);
        let raw_dst = src.data_mut(0);
        for (i, &val) in stereo_f32.iter().enumerate() {
            let b = val.to_le_bytes();
            let off = i * 4;
            raw_dst[off..off + 4].copy_from_slice(&b);
        }

        let mut dst = ffmpeg_next::util::frame::audio::Audio::new(
            self.a_sample_fmt,
            n_samples,
            ffmpeg_next::ChannelLayout::STEREO,
        );
        dst.set_rate(self.sample_rate);
        self.a_resampler.run(&src, &mut dst)?;
        dst.set_pts(Some(self.a_pts_samples));
        self.a_pts_samples += n_samples as i64;

        self.a_encoder.send_frame(&dst)?;
        self.drain_audio_packets()?;
        Ok(())
    }

    fn drain_video_packets(&mut self) -> Result<(), IoError> {
        let enc_tb = self.v_encoder.time_base();
        let st_tb = self.octx.stream(self.v_stream_idx).unwrap().time_base();
        let mut pkt = ffmpeg_next::Packet::empty();
        while self.v_encoder.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(self.v_stream_idx);
            pkt.rescale_ts(enc_tb, st_tb);
            pkt.write_interleaved(&mut self.octx)?;
        }
        Ok(())
    }

    fn drain_audio_packets(&mut self) -> Result<(), IoError> {
        let enc_tb = self.a_encoder.time_base();
        let st_tb = self.octx.stream(self.a_stream_idx).unwrap().time_base();
        let mut pkt = ffmpeg_next::Packet::empty();
        while self.a_encoder.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(self.a_stream_idx);
            pkt.rescale_ts(enc_tb, st_tb);
            pkt.write_interleaved(&mut self.octx)?;
        }
        Ok(())
    }

    /// Flush encoders, write MP4 trailer (`+faststart`), and finalize file.
    pub fn finish(mut self) -> Result<SelectedEncoders, IoError> {
        if !self.a_pending_stereo.is_empty() {
            let rem: Vec<f32> = std::mem::take(&mut self.a_pending_stereo);
            // Zero-pad last partial AAC frame so encoder accepts cleanly
            let mut padded = rem;
            let target = self.a_frame_size * 2;
            if padded.len() < target {
                padded.resize(target, 0.0);
            }
            self.encode_audio_chunk(&padded)?;
        }
        self.v_encoder.send_eof()?;
        self.drain_video_packets()?;
        self.a_encoder.send_eof()?;
        self.drain_audio_packets()?;
        self.octx.write_trailer()?;
        Ok(self.selected_encoders)
    }
}
