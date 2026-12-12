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
