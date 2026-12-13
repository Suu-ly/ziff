use super::*;
use crate::motion::{ENTRANCE_DURATION, entrance_progress};
use std::time::Instant;

pub(super) enum Placement {
    TopCenter,
    Control(Bounds<Pixels>),
    Pointer { at: Point<Pixels>, margin: Pixels },
}

impl Placement {
    // Clamp the final rectangle first, then project the trigger onto that rectangle.
    fn origin(
        &self,
        viewport: Bounds<Pixels>,
        extent: Size<Pixels>,
        rem: Pixels,
        scale: f32,
    ) -> Point<Pixels> {
        let (desired, trigger, margin) = match self {
            Self::TopCenter => {
                let center = point(viewport.center().x, viewport.top() + rem * 4.);
                (
                    center - point(extent.width * 0.5, px(0.)),
                    center,
                    rem * 0.5,
                )
            }
            Self::Control(control) => {
                let margin = rem * 0.5;
                let gap = rem * 0.25;
                let below = control.bottom() + gap;
                let top = if below + extent.height <= viewport.bottom() - margin {
                    below
                } else {
                    control.top() - gap - extent.height
                };
                (point(control.left(), top), control.center(), margin)
            }
            Self::Pointer { at, margin } => (*at, *at, *margin),
        };
        let start = point(
            desired
                .x
                .min(viewport.right() - margin - extent.width)
                .max(viewport.left() + margin),
            desired
                .y
                .min(viewport.bottom() - margin - extent.height)
                .max(viewport.top() + margin),
        );
        let pivot = point(
            trigger.x.clamp(start.x, start.x + extent.width),
            trigger.y.clamp(start.y, start.y + extent.height),
        );
        start + (pivot - start) * (1. - scale)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Entrance {
    pub scale: f32,
    pub opacity: f32,
}

// Lifetime follows consecutive frames of this opening. Finishing (or disabling)
// an entrance retains a settled state until the surface is dismissed.
struct EntranceClock(Option<Instant>);

impl Viewer {
    pub(super) fn entrance(
        &self,
        key: impl Into<ElementId>,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> Entrance {
        let now = cx.background_executor().now();
        w.with_global_id(key.into(), |id, w| {
            w.with_element_state(id, |previous: Option<EntranceClock>, w| {
                let start = previous.map_or(Some(now), |clock| clock.0).filter(|&t| {
                    self.state.animations.floating && now.duration_since(t) < ENTRANCE_DURATION
                });
                let opacity = start.map_or(1., |t| {
                    w.request_animation_frame();
                    entrance_progress(now.duration_since(t))
                });
                (
                    Entrance {
                        opacity,
                        scale: 0.97 + 0.03 * opacity,
                    },
                    EntranceClock(start),
                )
            })
        })
    }
}

impl Entrance {
    pub fn panel(self, panel: Stateful<Div>, placement: Placement) -> impl IntoElement {
        self.place(panel, move |_, _| Some(placement))
    }

    pub fn place(
        self,
        panel: Stateful<Div>,
        placement: impl FnOnce(&mut Window, &mut App) -> Option<Placement> + 'static,
    ) -> impl IntoElement {
        let mut panel = panel.opacity(self.opacity).into_any_element();
        canvas(
            move |viewport, w, cx| {
                let placement = placement(w, cx)?;
                let rem = w.rem_size();
                let scaled = rem * self.scale;
                // Use the same geometry for layout, hit testing, text and paint.
                w.with_rem_size(Some(scaled), |w| {
                    let extent = panel.layout_as_root(
                        size(AvailableSpace::MaxContent, AvailableSpace::MinContent),
                        w,
                        cx,
                    );
                    let origin = placement.origin(viewport, extent / self.scale, rem, self.scale);
                    panel.prepaint_at(origin, w, cx);
                    Some((panel, scaled))
                })
            },
            |_, panel, w, cx| {
                if let Some((mut panel, rem)) = panel {
                    w.with_rem_size(Some(rem), |w| panel.paint(w, cx));
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::{Placement, entrance_progress};
    use gpui::{Bounds, point, px, size};
    use std::time::Duration;

    #[test]
    fn entrance_uses_the_requested_curve_and_duration() {
        assert_eq!(entrance_progress(Duration::ZERO), 0.);
        // For these control points x(t) = t³ and y(t) = 3t² - 2t³.
        assert!((entrance_progress(Duration::from_millis(75)) - 0.8898816).abs() < 0.00001);
        assert!(entrance_progress(Duration::from_millis(149)) < 1.);
        assert_eq!(entrance_progress(Duration::from_millis(150)), 1.);
    }

    #[test]
    fn entrance_pivots_follow_the_positioned_panel() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(850.), px(540.)));
        let extent = size(px(400.), px(200.));
        let start = |placement: Placement| placement.origin(viewport, extent, px(16.), 0.97);
        let center = start(Placement::TopCenter);
        assert_eq!(center, point(px(231.), px(64.)));
        let near_corner = start(Placement::Pointer {
            at: point(px(849.), px(539.)),
            margin: px(4.),
        });
        assert_eq!(near_corner, point(px(458.), px(342.)));
        let above = start(Placement::Control(Bounds::new(
            point(px(732.), px(446.)),
            size(px(60.), px(44.)),
        )));
        assert!((above.x - px(451.6)).abs() < px(0.01));
        assert_eq!(above.y, px(248.));
    }
}
