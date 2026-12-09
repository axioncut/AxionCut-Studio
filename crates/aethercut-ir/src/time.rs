//! Exact rational timebase (`7_056_000_000` ticks/sec = 10x Flicks).
//!
//! Guarantees exact integer tick counts for:
//! - 23.976 (24000/1001), 24, 25, 29.97 (30000/1001), 30, 48, 50, 59.94, 60 fps
//! - 1 microsecond (`AV_TIME_BASE`, MKV/WebM, WebCodecs) = 7_056 ticks
//! - 44.1 kHz, 48 kHz, 96 kHz, 384 kHz audio sample rates
//!
//! All intermediate multiplications use `i128` to prevent overflow even on multi-hour projects.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Exact ticks per second (10x Flicks).
pub const TICKS_PER_SEC: i64 = 7_056_000_000;
/// Exact ticks per millisecond.
pub const TICKS_PER_MS: i64 = 7_056_000;
/// Exact ticks per microsecond (`1_000_000` µs/s).
pub const TICKS_PER_US: i64 = 7_056;

/// Signed 64-bit tick timestamp/duration (covers > 41 years).
pub type Tick = i64;

#[derive(Debug, Error)]
pub enum TimeError {
    #[error("invalid rational rate: {num}/{den}")]
    InvalidRate { num: u32, den: u32 },
    #[error("tick arithmetic overflow")]
    Overflow,
}

/// Exact rational frame rate (e.g. `30/1` or `30000/1001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
}

impl FrameRate {
    pub const FPS_23_976: Self = Self { num: 24_000, den: 1_001 };
    pub const FPS_24: Self = Self { num: 24, den: 1 };
    pub const FPS_25: Self = Self { num: 25, den: 1 };
    pub const FPS_29_97: Self = Self { num: 30_000, den: 1_001 };
    pub const FPS_30: Self = Self { num: 30, den: 1 };
    pub const FPS_50: Self = Self { num: 50, den: 1 };
    pub const FPS_59_94: Self = Self { num: 60_000, den: 1_001 };
    pub const FPS_60: Self = Self { num: 60, den: 1 };

    pub fn new(num: u32, den: u32) -> Result<Self, TimeError> {
        if num == 0 || den == 0 {
            return Err(TimeError::InvalidRate { num, den });
        }
        Ok(Self { num, den })
    }

    /// Exact ticks per single frame using `i128` intermediate math.
    pub fn ticks_per_frame(self) -> Result<Tick, TimeError> {
        if self.num == 0 || self.den == 0 {
            return Err(TimeError::InvalidRate {
                num: self.num,
                den: self.den,
            });
        }
        let numer = (TICKS_PER_SEC as i128) * (self.den as i128);
        let ticks = numer / (self.num as i128);
        Tick::try_from(ticks).map_err(|_| TimeError::Overflow)
    }

    /// Convert a frame index to exact ticks.
    pub fn frame_to_ticks(self, frame_index: i64) -> Result<Tick, TimeError> {
        if self.num == 0 || self.den == 0 {
            return Err(TimeError::InvalidRate {
                num: self.num,
                den: self.den,
            });
        }
        let numer = (frame_index as i128)
            .checked_mul(TICKS_PER_SEC as i128)
            .and_then(|v| v.checked_mul(self.den as i128))
            .ok_or(TimeError::Overflow)?;
        let ticks = numer / (self.num as i128);
        Tick::try_from(ticks).map_err(|_| TimeError::Overflow)
    }

    /// Convert ticks to the floor frame index.
    pub fn ticks_to_frame_floor(self, ticks: Tick) -> Result<i64, TimeError> {
        if self.num == 0 || self.den == 0 {
            return Err(TimeError::InvalidRate {
                num: self.num,
                den: self.den,
            });
        }
        let numer = (ticks as i128)
            .checked_mul(self.num as i128)
            .ok_or(TimeError::Overflow)?;
        let denom = (TICKS_PER_SEC as i128)
            .checked_mul(self.den as i128)
            .ok_or(TimeError::Overflow)?;
        let frames = numer.div_euclid(denom);
        i64::try_from(frames).map_err(|_| TimeError::Overflow)
    }

    pub fn as_f64(self) -> f64 {
        if self.den == 0 {
            return 0.0;
        }
        (self.num as f64) / (self.den as f64)
    }
}

/// Convert seconds (f64) to nearest ticks (for UI/CLI convenience only; IR always stores ticks).
pub fn seconds_to_ticks(seconds: f64) -> Tick {
    (seconds * (TICKS_PER_SEC as f64)).round() as Tick
}

/// Convert ticks to seconds (f64).
pub fn ticks_to_seconds(ticks: Tick) -> f64 {
    (ticks as f64) / (TICKS_PER_SEC as f64)
}

/// Exact conversion from microseconds (`AV_TIME_BASE = 1_000_000`) to ticks.
pub fn micros_to_ticks(micros: i64) -> Result<Tick, TimeError> {
    let v = (micros as i128)
        .checked_mul(TICKS_PER_US as i128)
        .ok_or(TimeError::Overflow)?;
    Tick::try_from(v).map_err(|_| TimeError::Overflow)
}

/// Exact conversion from milliseconds to ticks.
pub fn millis_to_ticks(millis: i64) -> Result<Tick, TimeError> {
    let v = (millis as i128)
        .checked_mul(TICKS_PER_MS as i128)
        .ok_or(TimeError::Overflow)?;
    Tick::try_from(v).map_err(|_| TimeError::Overflow)
}

/// Convert ticks to microseconds (floor).
pub fn ticks_to_micros(ticks: Tick) -> i64 {
    ((ticks as i128).div_euclid(TICKS_PER_US as i128)) as i64
}

/// Convert FFmpeg packet/frame PTS in rational `time_base = num/den` into exact ticks using `i128`.
pub fn rational_pts_to_ticks(pts: i64, tb_num: i32, tb_den: i32) -> Result<Tick, TimeError> {
    if tb_num <= 0 || tb_den <= 0 {
        return Err(TimeError::InvalidRate {
            num: tb_num.max(0) as u32,
            den: tb_den.max(0) as u32,
        });
    }
    let numer = (pts as i128)
        .checked_mul(tb_num as i128)
        .and_then(|v| v.checked_mul(TICKS_PER_SEC as i128))
        .ok_or(TimeError::Overflow)?;
    // Round to nearest tick for arbitrary container timebases
    let den = tb_den as i128;
    let rounded = if numer >= 0 {
        (numer + den / 2) / den
    } else {
        (numer - den / 2) / den
    };
    Tick::try_from(rounded).map_err(|_| TimeError::Overflow)
}

/// Convert audio sample index at `sample_rate` Hz into exact ticks using `i128`.
pub fn samples_to_ticks(samples: i64, sample_rate: u32) -> Result<Tick, TimeError> {
    if sample_rate == 0 {
        return Err(TimeError::InvalidRate { num: 0, den: 1 });
    }
    let numer = (samples as i128)
        .checked_mul(TICKS_PER_SEC as i128)
        .ok_or(TimeError::Overflow)?;
    let ticks = numer / (sample_rate as i128);
    Tick::try_from(ticks).map_err(|_| TimeError::Overflow)
}

/// Convert ticks to exact audio sample index (floor) at `sample_rate` Hz using `i128`.
pub fn ticks_to_samples_floor(ticks: Tick, sample_rate: u32) -> Result<i64, TimeError> {
    if sample_rate == 0 {
        return Err(TimeError::InvalidRate { num: 0, den: 1 });
    }
    let numer = (ticks as i128)
        .checked_mul(sample_rate as i128)
        .ok_or(TimeError::Overflow)?;
    let samples = numer.div_euclid(TICKS_PER_SEC as i128);
    i64::try_from(samples).map_err(|_| TimeError::Overflow)
}

/// Exact NTSC / arbitrary-rate audio sample cadence accumulator.
///
/// For `29.97 fps (30000/1001)` at `48_000 Hz`, each video frame averages `1601.6` samples;
/// this accumulator emits the exact 5-frame sequence `[1602, 1601, 1602, 1601, 1602]`
/// with zero cumulative drift over arbitrary durations.
#[derive(Debug, Clone)]
pub struct AudioCadenceAccumulator {
    fps: FrameRate,
    sample_rate: u32,
    frame_index: i64,
    emitted_samples: i64,
}

impl AudioCadenceAccumulator {
    pub fn new(fps: FrameRate, sample_rate: u32) -> Self {
        Self {
            fps,
            sample_rate,
            frame_index: 0,
            emitted_samples: 0,
        }
    }

    /// Returns the exact integer number of audio samples belonging to the next video frame.
    pub fn next_frame_samples(&mut self) -> Result<usize, TimeError> {
        if self.fps.num == 0 || self.fps.den == 0 {
            return Err(TimeError::InvalidRate {
                num: self.fps.num,
                den: self.fps.den,
            });
        }
        self.frame_index += 1;
        // Exact cumulative sample position at end of `frame_index`, rounded to nearest integer:
        // round(frame_index * sample_rate * fps.den / fps.num)
        let numer = (self.frame_index as i128)
            .checked_mul(self.sample_rate as i128)
            .and_then(|v| v.checked_mul(self.fps.den as i128))
            .ok_or(TimeError::Overflow)?;
        let den = self.fps.num as i128;
        let target_total = ((numer + den / 2) / den) as i64;
        let delta = (target_total - self.emitted_samples).max(0) as usize;
        self.emitted_samples = target_total;
        Ok(delta)
    }
}

/// Format ticks as `HH:MM:SS:FF` (non-drop display timecode).
pub fn format_timecode(ticks: Tick, fps: FrameRate) -> String {
    let clamped = ticks.max(0);
    let total_frames = fps.ticks_to_frame_floor(clamped).unwrap_or(0);
    let fps_int = fps.as_f64().round().max(1.0) as i64;
    let frames = total_frames % fps_int;
    let total_secs = total_frames / fps_int;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    format!("{hours:02}:{mins:02}:{secs:02}:{frames:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_divisibility_for_all_standard_rates() {
        // NTSC & standard video rates must divide TICKS_PER_SEC * den with zero remainder
        let rates = [
            FrameRate::FPS_23_976,
            FrameRate::FPS_24,
            FrameRate::FPS_25,
            FrameRate::FPS_29_97,
            FrameRate::FPS_30,
            FrameRate::FPS_50,
            FrameRate::FPS_59_94,
            FrameRate::FPS_60,
        ];
        for r in rates {
            assert_eq!(
                ((TICKS_PER_SEC as i128) * (r.den as i128)) % (r.num as i128),
                0,
                "rate {}/{} not exact",
                r.num,
                r.den
            );
        }
        assert_eq!(FrameRate::FPS_23_976.ticks_per_frame().unwrap(), 294_294_000);
        assert_eq!(FrameRate::FPS_29_97.ticks_per_frame().unwrap(), 235_435_200);
        // Microseconds exact
        assert_eq!(TICKS_PER_SEC % 1_000_000, 0);
        assert_eq!(micros_to_ticks(1).unwrap(), 7_056);
        // Audio rates exact
        for sr in [44_100i64, 48_000, 96_000, 384_000] {
            assert_eq!(TICKS_PER_SEC % sr, 0, "sample rate {sr} not exact");
        }
    }

    #[test]
    fn no_overflow_on_ten_hour_project() {
        let ten_hours_ticks = 10 * 3600 * TICKS_PER_SEC;
        let samples = ticks_to_samples_floor(ten_hours_ticks, 48_000).unwrap();
        assert_eq!(samples, 10 * 3600 * 48_000);
        let back = samples_to_ticks(samples, 48_000).unwrap();
        assert_eq!(back, ten_hours_ticks);

        let frames_2997 = FrameRate::FPS_29_97
            .ticks_to_frame_floor(ten_hours_ticks)
            .unwrap();
        assert!(frames_2997 > 1_000_000);
    }

    #[test]
    fn ntsc_2997_audio_5_frame_cadence_is_exact() {
        let mut acc = AudioCadenceAccumulator::new(FrameRate::FPS_29_97, 48_000);
        let seq: Vec<usize> = (0..5).map(|_| acc.next_frame_samples().unwrap()).collect();
        assert_eq!(seq, vec![1602, 1601, 1602, 1601, 1602]);
        assert_eq!(seq.iter().sum::<usize>(), 8008);

        // Verify 30000 frames (= exactly 1001 seconds) emit exactly 48_048_000 samples (0 drift!)
        let mut acc_long = AudioCadenceAccumulator::new(FrameRate::FPS_29_97, 48_000);
        let total: usize = (0..30_000)
            .map(|_| acc_long.next_frame_samples().unwrap())
            .sum();
        assert_eq!(total, 48_048_000);
    }
}
