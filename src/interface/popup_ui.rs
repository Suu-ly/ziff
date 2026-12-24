use super::*;
use crate::motion::{ENTRANCE_DURATION, entrance_progress};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy)]
pub(super) enum Elevation {
    Menu,
    Dialog,
}

impl Elevation {
    // Material Web elevation levels 2 and 3. Keep the key and ambient
    // shadows in logical pixels so they scale with the panel's corners.
    pub fn shadows(self, zoom: crate::zoom::Zoom) -> Vec<BoxShadow> {
        let (key_blur, offset, blur, spread) = match self {
            Self::Menu => (2., 2., 6., 2.),
            Self::Dialog => (3., 4., 8., 3.),
        };
        vec![
            BoxShadow {
                color: black().opacity(0.30),
                offset: point(px(0.), zoom.px(1.)),
                blur_radius: zoom.px(key_blur),
                spread_radius: px(0.),
            },
            BoxShadow {
                color: black().opacity(0.15),
                offset: point(px(0.), zoom.px(offset)),
                blur_radius: zoom.px(blur),
                spread_radius: zoom.px(spread),
            },
        ]
    }
}

// Project an already shaped line. The glyph IDs, byte offsets, decorations
// and wrapping decisions remain those of the settled panel.
pub(super) fn scaled_layout(raw: &LineLayout, scale: f32) -> Arc<LineLayout> {
    let mut runs = raw.runs.clone();
    for glyph in runs.iter_mut().flat_map(|run| &mut run.glyphs) {
        glyph.position *= scale;
    }
    Arc::new(LineLayout {
        font_size: raw.font_size * scale,
        width: raw.width * scale,
        ascent: raw.ascent * scale,
        descent: raw.descent * scale,
        runs,
        len: raw.len,
    })
}

pub(super) fn scaled_line(line: &WrappedLine, scale: f32) -> WrappedLine {
    let mut scaled = line.clone();
    *scaled = Arc::new(WrappedLineLayout {
        unwrapped_layout: scaled_layout(&line.unwrapped_layout, scale),
        wrap_boundaries: line.wrap_boundaries.clone(),
        wrap_width: line.wrap_width.map(|width| width * scale),
    });
    scaled
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    TopCenter,
    Center,
    Selection(Point<Pixels>),
    Control(Bounds<Pixels>),
    Pointer {
        at: Point<Pixels>,
        margin: Pixels,
    },
    Prepared {
        start: Point<Pixels>,
        pivot: Point<Pixels>,
    },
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
        let (start, pivot) = self.anchors(viewport, extent, rem);
        start + (pivot - start) * (1. - scale)
    }

    pub(super) fn prepare(self, extent: Size<Pixels>, w: &Window) -> Self {
        let viewport = Bounds::new(Point::default(), w.viewport_size());
        let (start, pivot) = self.anchors(viewport, extent, w.rem_size());
        Self::Prepared { start, pivot }
    }

    fn anchors(
        &self,
        viewport: Bounds<Pixels>,
        extent: Size<Pixels>,
        rem: Pixels,
    ) -> (Point<Pixels>, Point<Pixels>) {
        let (desired, trigger, margin) = match self {
            Self::Prepared { start, pivot } => return (*start, *pivot),
            Self::Center => (
                viewport.center() - point(extent.width * 0.5, extent.height * 0.5),
                viewport.center(),
                rem * 0.5,
            ),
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
            Self::Selection(at) => {
                let above = at.y - extent.height - rem * (6. / 16.);
                let y = if above >= viewport.top() {
                    above
                } else {
                    at.y + rem * (22. / 16.)
                };
                (point(at.x + rem * 0.25, y), *at, px(0.))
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
        (start, pivot)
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

// GPUI clips to rectangles. Split the backdrop into non-overlapping strips
// around the rounded panel so the scrim and both shadows are painted only once.
fn backdrop_regions(
    viewport: Bounds<Pixels>,
    panel: Bounds<Pixels>,
    radius: Pixels,
) -> Vec<Bounds<Pixels>> {
    const STEPS: usize = 8;
    let mut regions = Vec::with_capacity(4 + 4 * STEPS);
    regions.push(Bounds::from_corners(
        viewport.origin,
        point(viewport.right(), panel.top()),
    ));
    regions.push(Bounds::from_corners(
        point(viewport.left(), panel.bottom()),
        viewport.bottom_right(),
    ));
    let mut sides = |top, bottom, inset| {
        regions.push(Bounds::from_corners(
            point(viewport.left(), top),
            point(panel.left() + inset, bottom),
        ));
        regions.push(Bounds::from_corners(
            point(panel.right() - inset, top),
            point(viewport.right(), bottom),
        ));
    };
    sides(panel.top() + radius, panel.bottom() - radius, px(0.));
    // Sample the arc more closely near the top and bottom edges.
    let step = std::f32::consts::FRAC_PI_2 / STEPS as f32;
    let mut start = px(0.);
    for i in 1..=STEPS {
        let angle = i as f32 * step;
        let end = radius * (1. - angle.cos().max(0.));
        let inset = radius * (1. - (angle - step / 2.).sin());
        sides(panel.top() + start, panel.top() + end, inset);
        sides(panel.bottom() - end, panel.bottom() - start, inset);
        start = end;
    }
    regions
}

impl Entrance {
    // GPUI applies opacity to each paint operation. An unmasked shadow or
    // scrim would darken the workspace through the translucent panel.
    pub fn picker_backdrop(self, dim: f32, zoom: crate::zoom::Zoom) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let viewport = w.content_mask().bounds;
                let radius = dp(POPUP_RADIUS).to_pixels(w.rem_size());
                let corners = Corners::all(radius).clamp_radii_for_quad_size(bounds.size);
                let shadows = Elevation::Dialog.shadows(zoom);
                let paint = |w: &mut Window| {
                    w.paint_quad(fill(viewport, black().opacity(dim)));
                    w.paint_shadows(bounds, corners, &shadows);
                };
                if self.opacity >= 1. {
                    paint(w);
                } else if self.opacity > 0. {
                    // GPUI culls shadows by their unblurred bounds. Include
                    // the key shadow's vertical offset at the outer edge.
                    let edge = shadows[0].offset.y + px(0.01);
                    let panel = bounds.inset(edge);
                    for region in backdrop_regions(viewport, panel, corners.top_left - edge) {
                        w.with_content_mask(Some(ContentMask { bounds: region }), paint);
                    }
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub fn panel(
        self,
        panel: impl Styled + IntoElement + 'static,
        placement: Placement,
    ) -> impl IntoElement {
        self.place(move |_, _| Some((panel, placement)))
    }

    pub fn place<T: Styled + IntoElement + 'static>(
        self,
        resolve: impl FnOnce(&mut Window, &mut App) -> Option<(T, Placement)> + 'static,
    ) -> impl IntoElement {
        canvas(
            move |viewport, w, cx| {
                let (panel, placement) = resolve(w, cx)?;
                let mut panel = panel.opacity(self.opacity).into_any_element();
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
    use super::{Elevation, Placement, backdrop_regions, entrance_progress};
    use crate::zoom::Zoom;
    use gpui::{Bounds, point, px, size};
    use std::time::Duration;

    #[test]
    fn picker_backdrop_skips_the_interior_and_covers_the_exterior_once() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        for height in [36., 320.] {
            let panel = Bounds::new(point(px(80.), px(64.)), size(px(540.), px(height)));
            let radius = px(20.).min(panel.size.height / 2.);
            let regions = backdrop_regions(viewport, panel, radius);
            let coverage = |x, y| {
                regions
                    .iter()
                    .filter(|r| r.contains(&point(px(x), px(y))))
                    .count()
            };
            for (x, y) in [(200., 82.), (350., 64. + height - 8.), (90., 74.)] {
                assert_eq!(coverage(x, y), 0, "inside at {x}, {y}");
            }
            for (x, y) in [
                (200., 48.),
                (44., 81.),
                (680., 81.),
                (350., 530.),
                (82., 66.),
            ] {
                assert_eq!(coverage(x, y), 1, "outside at {x}, {y}");
            }
            for (i, region) in regions.iter().enumerate() {
                for other in &regions[..i] {
                    assert!(region.intersect(other).is_empty());
                }
            }
        }
    }

    #[test]
    fn floating_shadows_scale_with_the_panel() {
        let zoom = Zoom::default().stepped(1);
        for (level, key_blur, offset, blur, spread) in [
            (Elevation::Menu, 2., 2., 6., 2.),
            (Elevation::Dialog, 3., 4., 8., 3.),
        ] {
            let shadows = level.shadows(zoom);
            let [key, ambient] = shadows.as_slice() else {
                panic!("expected key and ambient shadows");
            };
            assert_eq!(key.color.a, 0.30);
            assert_eq!(key.offset, point(px(0.), zoom.px(1.)));
            assert_eq!(key.blur_radius, zoom.px(key_blur));
            assert_eq!(key.spread_radius, px(0.));
            assert_eq!(ambient.color.a, 0.15);
            assert_eq!(ambient.offset, point(px(0.), zoom.px(offset)));
            assert_eq!(ambient.blur_radius, zoom.px(blur));
            assert_eq!(ambient.spread_radius, zoom.px(spread));
        }
    }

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
