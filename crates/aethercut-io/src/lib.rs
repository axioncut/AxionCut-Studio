//! AetherCut Hardware Media I/O:
//! LGPL FFmpeg demux/mux/decode/encode, mandatory VFR-PTS SQLite index,
//! Rec.709 (`1-1-1`) color tag enforcement, and runtime encoder probing.

pub mod decoder;
pub mod encoder;
pub mod probe;
pub mod vfr_index;

pub use decoder::{DecodedAudioBuffer, DecodedVideoFrame, DecoderPool, decode_audio_pcm_f32};
pub use encoder::{ExportConfig, Mp4Exporter, SelectedEncoders, probe_available_encoders};
pub use probe::{IoError, ProbedMedia, VideoColorInfo, ensure_ffmpeg_init, probe_and_index, sha256_file};
pub use vfr_index::{FrameIndexEntry, FrameIndexStore, FrameLookup, IndexError, VfrAnalysis, analyze_vfr};

#[cfg(test)]
mod integration_tests {
    use super::*;
    use aethercut_ir::{ColorBranch, FrameRate, TICKS_PER_SEC};
    use std::path::PathBuf;

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    #[test]
    fn probe_and_decode_vfr_fixture_detects_vfr_and_holds_pts() {
        let path = fixture_path("vfr_screencast.mkv");
        if !path.exists() {
            return; // Fixture not generated in stripped env
        }
        let mut store = FrameIndexStore::open_in_memory().unwrap();
        let probed = probe_and_index(&path, "vfr_1", ColorBranch::Graphics, &mut store).unwrap();
        assert!(probed.asset.is_vfr, "vfr_screencast.mkv must be detected as VFR");
        assert_eq!(probed.asset.width, Some(1920));
        assert_eq!(probed.asset.height, Some(1080));

        let v_idx = probed.video_stream_idx.unwrap();
        let mut pool = DecoderPool::new(4);
        let f0 = pool
            .decode_video_at(&path, &probed.asset.sha256, v_idx, 0, &store)
            .unwrap();
        assert_eq!(f0.rgba.len(), 1920 * 1080 * 4);

        let f_mid = pool
            .decode_video_at(&path, &probed.asset.sha256, v_idx, 3 * TICKS_PER_SEC, &store)
            .unwrap();
        assert!(f_mid.pts_tick <= 3 * TICKS_PER_SEC);
        assert!(f_mid.pts_tick > 2 * TICKS_PER_SEC);
    }

    #[test]
    fn roundtrip_mp4_export_writes_rec709_color_tags() {
        let out_path = std::env::temp_dir().join("aethercut_m2_roundtrip_test.mp4");
        let _ = std::fs::remove_file(&out_path);

        let cfg = ExportConfig {
            width: 320,
            height: 180,
            fps: FrameRate::FPS_30,
            video_bitrate: 1_500_000,
            audio_sample_rate: 48_000,
            audio_bitrate: 128_000,
        };
        let mut exporter = Mp4Exporter::create(&out_path, &cfg).unwrap();
        let mut frame = vec![0u8; 320 * 180 * 4];
        for px in frame.as_chunks_mut::<4>().0 {
            px[0] = 30;
            px[1] = 64;
            px[2] = 175;
            px[3] = 255;
        }
        // 15 frames (= 0.5 s) + 0.5 s of 440 Hz stereo audio
        for _ in 0..15 {
            exporter.write_video_rgba8(&frame).unwrap();
        }
        let mut audio = Vec::with_capacity(24_000 * 2);
        for i in 0..24_000 {
            let s = (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / 48_000.0).sin() * 0.2;
            audio.push(s);
            audio.push(s);
        }
        exporter.write_audio_stereo_f32(&audio).unwrap();
        let encs = exporter.finish().unwrap();
        assert!(!encs.video_encoder.is_empty());

        // Re-probe exported MP4 and verify Rec.709 color tags
        let mut store = FrameIndexStore::open_in_memory().unwrap();
        let probed = probe_and_index(&out_path, "out", ColorBranch::Camera, &mut store).unwrap();
        let color = probed.color_info.expect("color info present");
        assert!(color.primaries.contains("BT709"), "primaries={:?}", color.primaries);
        assert!(color.transfer.contains("BT709"), "transfer={:?}", color.transfer);
        assert!(color.space.contains("BT709"), "space={:?}", color.space);
        assert!(!color.is_full_range, "expected TV/MPEG range");
        let _ = std::fs::remove_file(&out_path);
    }
}
