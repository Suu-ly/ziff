use gpui::{Pixels, Rems, px, rems};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Zoom(u16);

impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

impl Zoom {
    const LEVELS: [u16; 9] = [75, 85, 100, 110, 125, 140, 150, 175, 200];
    pub fn stepped(self, direction: i32) -> Self {
        match direction {
            1 => Self(
                Self::LEVELS
                    .into_iter()
                    .find(|&z| z > self.0)
                    .unwrap_or(200),
            ),
            -1 => Self(
                Self::LEVELS
                    .into_iter()
                    .rev()
                    .find(|&z| z < self.0)
                    .unwrap_or(75),
            ),
            _ => Self::default(),
        }
    }
    pub fn factor(self) -> f32 {
        f32::from(self.0.clamp(75, 200)) / 100.
    }
    pub fn px(self, points: f32) -> Pixels {
        px(points * self.factor())
    }
}

pub fn dp(points: f32) -> Rems {
    rems(points / 16.)
}

// CSS snaps a positive border down to an integral number of device pixels,
// but never lets it disappear. GPUI expects the result in logical points.
fn snapped_border(zoom: f32, scale: f32) -> Pixels {
    px((zoom * scale).floor().max(1.) / scale)
}

pub(crate) fn border_width(window: &gpui::Window) -> Pixels {
    snapped_border(f32::from(window.rem_size()) / 16., window.scale_factor())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_borders_at_every_zoom_level() {
        for (level, retina) in Zoom::LEVELS.into_iter().zip([1, 1, 2, 2, 2, 2, 3, 3, 4]) {
            let zoom = Zoom(level).factor();
            assert_eq!(
                snapped_border(zoom, 1.),
                px(if level == 200 { 2. } else { 1. })
            );
            assert_eq!(snapped_border(zoom, 2.), px(retina as f32 / 2.));
        }
    }
}
