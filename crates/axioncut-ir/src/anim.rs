//! Keyframe, Bezier, and Spring-Physics animation evaluator (deterministic at any Tick).

use crate::time::{Tick, ticks_to_seconds};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Interpolation {
    Hold,
    #[default]
    Linear,
    CubicBezier {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Spring {
        mass: f64,
        stiffness: f64,
        damping: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyframe<T> {
    /// Tick offset relative to clip start.
    pub tick: Tick,
    pub value: T,
    #[serde(default)]
    pub interpolation: Interpolation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Animatable<T> {
    Static(T),
    Keyframed { keyframes: Vec<Keyframe<T>> },
}

impl<T: Default> Default for Animatable<T> {
    fn default() -> Self {
        Self::Static(T::default())
    }
}

impl<T> Animatable<T> {
    pub fn constant(value: T) -> Self {
        Self::Static(value)
    }
}

pub trait Interpolate: Clone + Default {
    fn lerp(&self, other: &Self, t: f64) -> Self;
}

impl Interpolate for f32 {
    fn lerp(&self, other: &Self, t: f64) -> Self {
        (*self as f64 + (*other as f64 - *self as f64) * t) as f32
    }
}

impl Interpolate for f64 {
    fn lerp(&self, other: &Self, t: f64) -> Self {
        *self + (*other - *self) * t
    }
}

impl Interpolate for [f32; 2] {
    fn lerp(&self, other: &Self, t: f64) -> Self {
        [self[0].lerp(&other[0], t), self[1].lerp(&other[1], t)]
    }
}

impl Interpolate for [f32; 4] {
    fn lerp(&self, other: &Self, t: f64) -> Self {
        [
            self[0].lerp(&other[0], t),
            self[1].lerp(&other[1], t),
            self[2].lerp(&other[2], t),
            self[3].lerp(&other[3], t),
        ]
    }
}

impl<T: Interpolate> Animatable<T> {
    /// Deterministic evaluation at clip-local `tick`.
    pub fn evaluate(&self, tick: Tick) -> T {
        match self {
            Animatable::Static(v) => v.clone(),
            Animatable::Keyframed { keyframes } => {
                if keyframes.is_empty() {
                    return T::default();
                }
                if keyframes.len() == 1 || tick <= keyframes[0].tick {
                    return keyframes[0].value.clone();
                }
                let last = &keyframes[keyframes.len() - 1];
                if tick >= last.tick {
                    return last.value.clone();
                }
                // Find enclosing segment
                for pair in keyframes.windows(2) {
                    let a = &pair[0];
                    let b = &pair[1];
                    if tick >= a.tick && tick <= b.tick {
                        let span = (b.tick - a.tick).max(1);
                        let u = ((tick - a.tick) as f64) / (span as f64);
                        let eased = match a.interpolation {
                            Interpolation::Hold => 0.0,
                            Interpolation::Linear => u,
                            Interpolation::CubicBezier { x1, y1, x2, y2 } => {
                                eval_cubic_bezier(u, x1, y1, x2, y2)
                            }
                            Interpolation::Spring {
                                mass,
                                stiffness,
                                damping,
                            } => {
                                let elapsed = ticks_to_seconds(tick - a.tick);
                                eval_spring(elapsed, mass, stiffness, damping)
                            }
                        };
                        return a.value.lerp(&b.value, eased);
                    }
                }
                last.value.clone()
            }
        }
    }
}

/// Solve CSS-style cubic-bezier(x1, y1, x2, y2) deterministically via Newton-Raphson + bisection.
fn eval_cubic_bezier(x: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let sample_x = |t: f64| ((3.0 * (1.0 - t) * (1.0 - t) * x1) + (3.0 * (1.0 - t) * t * x2) + t * t) * t;
    let sample_dx = |t: f64| {
        let a = 3.0 * (1.0 - t) * (1.0 - t) * x1;
        let b = 6.0 * (1.0 - t) * t * (x2 - x1);
        let c = 3.0 * t * t * (1.0 - x2);
        a + b + c
    };
    let sample_y = |t: f64| ((3.0 * (1.0 - t) * (1.0 - t) * y1) + (3.0 * (1.0 - t) * t * y2) + t * t) * t;

    let mut t = x;
    let mut converged = false;
    for _ in 0..8 {
        let err = sample_x(t) - x;
        if err.abs() < 1e-7 {
            converged = true;
            break;
        }
        let d = sample_dx(t);
        if d.abs() < 1e-7 {
            break;
        }
        t = (t - err / d).clamp(0.0, 1.0);
    }
    if !converged {
        // Deterministic bisection fallback for steep/flat tangents
        let mut lo = 0.0f64;
        let mut hi = 1.0f64;
        t = x;
        for _ in 0..24 {
            let sx = sample_x(t);
            if (sx - x).abs() < 1e-7 {
                break;
            }
            if sx < x {
                lo = t;
            } else {
                hi = t;
            }
            t = 0.5 * (lo + hi);
        }
    }
    sample_y(t)
}

/// Closed-form damped harmonic oscillator from 0.0 toward 1.0 at `elapsed_sec`.
fn eval_spring(elapsed_sec: f64, mass: f64, stiffness: f64, damping: f64) -> f64 {
    let t = elapsed_sec.max(0.0);
    let m = mass.max(1e-4);
    let k = stiffness.max(1e-4);
    let c = damping.max(0.0);
    let w0 = (k / m).sqrt();
    let zeta = c / (2.0 * (k * m).sqrt());

    if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let decay = (-zeta * w0 * t).exp();
        1.0 - decay * ((wd * t).cos() + (zeta * w0 / wd) * (wd * t).sin())
    } else if (zeta - 1.0).abs() < 1e-6 {
        let decay = (-w0 * t).exp();
        1.0 - decay * (1.0 + w0 * t)
    } else {
        let r = (zeta * zeta - 1.0).sqrt();
        let s1 = -w0 * (zeta - r);
        let s2 = -w0 * (zeta + r);
        let c1 = s2 / (s2 - s1);
        let c2 = -s1 / (s2 - s1);
        1.0 - (c1 * (s1 * t).exp() + c2 * (s2 * t).exp())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::TICKS_PER_SEC;

    #[test]
    fn linear_and_hold_evaluation() {
        let anim = Animatable::Keyframed {
            keyframes: vec![
                Keyframe {
                    tick: 0,
                    value: 0.0_f64,
                    interpolation: Interpolation::Linear,
                },
                Keyframe {
                    tick: TICKS_PER_SEC,
                    value: 100.0_f64,
                    interpolation: Interpolation::Hold,
                },
                Keyframe {
                    tick: 2 * TICKS_PER_SEC,
                    value: 200.0_f64,
                    interpolation: Interpolation::Linear,
                },
            ],
        };
        assert!((anim.evaluate(TICKS_PER_SEC / 2) - 50.0).abs() < 1e-6);
        assert!((anim.evaluate(TICKS_PER_SEC + TICKS_PER_SEC / 2) - 100.0).abs() < 1e-6);
        assert!((anim.evaluate(2 * TICKS_PER_SEC) - 200.0).abs() < 1e-6);
    }

    #[test]
    fn spring_converges_and_overshoots_when_underdamped() {
        let anim = Animatable::Keyframed {
            keyframes: vec![
                Keyframe {
                    tick: 0,
                    value: 0.0_f64,
                    interpolation: Interpolation::Spring {
                        mass: 1.0,
                        stiffness: 180.0,
                        damping: 12.0,
                    },
                },
                Keyframe {
                    tick: 2 * TICKS_PER_SEC,
                    value: 1.0_f64,
                    interpolation: Interpolation::Linear,
                },
            ],
        };
        let peak = anim.evaluate(TICKS_PER_SEC / 4);
        assert!(peak > 1.0, "expected underdamped overshoot, got {peak}");
        let settled = anim.evaluate(2 * TICKS_PER_SEC);
        assert!((settled - 1.0).abs() < 1e-3);
    }
}
