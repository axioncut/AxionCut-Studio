//! High-precision Sinc audio resampling and clock-drift compensation using `rubato` 5.x.

use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use audioadapter_buffers::direct::InterleavedSlice;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("invalid sample rate: {0}")]
    InvalidSampleRate(u32),
    #[error("resampler error: {0}")]
    Resample(String),
}

/// Resample interleaved stereo `f32` audio from `in_rate` to `out_rate` with optional
/// clock-drift compensation in parts-per-million (`drift_ppm`).
///
/// Uses `rubato`'s high-quality Sinc resampler (never a phase-vocoder for micro-drift!).
pub fn resample_stereo_f32(
    interleaved_in: &[f32],
    in_rate: u32,
    out_rate: u32,
    drift_ppm: f64,
) -> Result<Vec<f32>, AudioError> {
    if in_rate == 0 || out_rate == 0 {
        return Err(AudioError::InvalidSampleRate(in_rate.min(out_rate)));
    }
    let in_frames = interleaved_in.len() / 2;
    if in_frames == 0 {
        return Ok(Vec::new());
    }
    if !drift_ppm.is_finite() || drift_ppm.abs() >= 500_000.0 {
        return Err(AudioError::Resample(format!(
            "drift_ppm out of valid range (-500000..500000): {drift_ppm}"
        )));
    }
    if in_rate == out_rate && drift_ppm.abs() < 1e-6 {
        return Ok(interleaved_in.to_vec());
    }

    let ratio = (out_rate as f64 / in_rate as f64) * (1.0 - drift_ppm * 1e-6);
    if !ratio.is_finite() || ratio <= 0.0 {
        return Err(AudioError::Resample(format!("invalid resample ratio: {ratio}")));
    }
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: Some(0.95),
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };

    let chunk_size = 1024usize.min(in_frames.max(64));
    let mut resampler = Async::<f32>::new_sinc(
        ratio,
        1.1,
        &params,
        chunk_size,
        2,
        FixedAsync::Input,
    )
    .map_err(|e| AudioError::Resample(e.to_string()))?;

    let expected_out = ((in_frames as f64) * ratio).ceil() as usize + 256;
    let mut out_interleaved = Vec::with_capacity(expected_out * 2);

    let mut pos = 0usize;
    let mut out_buf = vec![0.0f32; resampler.output_frames_max() * 2];

    while pos < in_frames {
        let remaining = in_frames - pos;
        if remaining >= chunk_size {
            let slice = &interleaved_in[pos * 2..(pos + chunk_size) * 2];
            let in_adapter = InterleavedSlice::new(slice, 2, chunk_size)
                .map_err(|e| AudioError::Resample(e.to_string()))?;
            let mut out_adapter = audioadapter_buffers::direct::InterleavedSlice::new_mut(
                &mut out_buf,
                2,
                resampler.output_frames_max(),
            )
            .map_err(|e| AudioError::Resample(e.to_string()))?;

            let (_, nbr_out) = resampler
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| AudioError::Resample(e.to_string()))?;
            out_interleaved.extend_from_slice(&out_buf[..nbr_out * 2]);
            pos += chunk_size;
        } else {
            // Partial final chunk: pad with zeros to chunk_size and trim output
            let mut padded = vec![0.0f32; chunk_size * 2];
            padded[..remaining * 2].copy_from_slice(&interleaved_in[pos * 2..in_frames * 2]);
            let in_adapter = InterleavedSlice::new(&padded, 2, chunk_size)
                .map_err(|e| AudioError::Resample(e.to_string()))?;
            let mut out_adapter = audioadapter_buffers::direct::InterleavedSlice::new_mut(
                &mut out_buf,
                2,
                resampler.output_frames_max(),
            )
            .map_err(|e| AudioError::Resample(e.to_string()))?;

            let (_, nbr_out) = resampler
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| AudioError::Resample(e.to_string()))?;
            let keep = ((remaining as f64) * ratio).round() as usize;
            let keep = keep.min(nbr_out);
            out_interleaved.extend_from_slice(&out_buf[..keep * 2]);
            pos = in_frames;
        }
    }

    Ok(out_interleaved)
}
