use gpui::{Animation, AnimationExt, Div, IntoElement, Styled};
use std::{f32::consts::TAU, time::Duration};

const PERIOD: Duration = Duration::from_secs(2);
pub(super) const DEFAULT_OPACITY: f32 = 0.19;

// Preserve the startup skeleton's relative contrast at lower base opacities.
pub(super) fn opacity(base: f32, elapsed: Duration) -> f32 {
    let phase = TAU * elapsed.as_secs_f32() / PERIOD.as_secs_f32();
    base * (1. + (0.045 / DEFAULT_OPACITY) * phase.cos())
}

pub(super) fn animated(bars: Div, base: f32) -> impl IntoElement {
    bars.with_animation(
        "skeleton-pulse",
        Animation::new(PERIOD).repeat(),
        move |bars, progress| bars.opacity(opacity(base, PERIOD.mul_f32(progress))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_preserves_the_startup_range_and_scales_with_the_base() {
        for (ms, expected) in [(0, 0.235), (500, 0.19), (1000, 0.145), (2000, 0.235)] {
            let elapsed = Duration::from_millis(ms);
            assert!((opacity(DEFAULT_OPACITY, elapsed) - expected).abs() < 1e-6);
            assert!((opacity(0.08, elapsed) - expected * 0.08 / 0.19).abs() < 1e-6);
        }
    }
}
