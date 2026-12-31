use super::*;
use crate::motion::{ENTRANCE_DURATION, entrance_progress};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy)]
pub(super) enum Elevation {
    Floating,
    Menu,
    Dialog,
}

impl Elevation {
    // Scale the key and ambient shadows with the panel's corners.
    pub fn shadows(self, zoom: crate::zoom::Zoom) -> Vec<BoxShadow> {
        let (key_blur, offset, blur, spread) = match self {
            // Material level 2 (3 dp) uses CSS blurs of 2 and 6. GPUI's
            // Metal shader takes the Gaussian standard deviation, half the blur.
            Self::Floating => (1., 2., 3., 2.),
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

// Wrap at the settled width so no words move between lines during entry.
pub(super) struct WrappedText {
    pub size: Size<Pixels>,
    lines: Vec<WrappedLine>,
    line_height: Pixels,
}

impl WrappedText {
    pub fn new(lines: Vec<WrappedLine>, line_height: Pixels) -> Self {
        let mut size = Size::<Pixels>::default();
        for line in &lines {
            let extent = line.size(line_height);
            size.width = size.width.max(extent.width.ceil());
            size.height += extent.height;
        }
        Self {
            size,
            lines,
            line_height,
        }
    }

    pub fn element(self, scale: f32) -> Div {
        let height = self.line_height * scale;
        div().h(self.size.height * scale).child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    let mut at = bounds.origin;
                    for line in &self.lines {
                        let frame = (scale != 1.).then(|| scaled_line(line, scale));
                        let _ = frame.as_ref().unwrap_or(line).paint(
                            at,
                            height,
                            TextAlign::Left,
                            None,
                            w,
                            cx,
                        );
                        at.y += line.size(height).height;
                    }
                },
            )
            .size_full(),
        )
    }
}

pub(super) fn control_gap(rem: Pixels) -> Pixels {
    dp(4.).to_pixels(rem)
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    TopCenter,
    Center,
    Selection(Point<Pixels>),
    Control(Bounds<Pixels>),
    ControlEnd(Bounds<Pixels>),
    AboveEnd(Bounds<Pixels>),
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
            Self::AboveEnd(control) => {
                // The caller sizes the panel to fit above the control. Keep
                // its bottom right corner fixed throughout the entrance.
                let pivot = point(control.right(), control.top() - control_gap(rem));
                return (pivot - point(extent.width, extent.height), pivot);
            }
            Self::Control(control) | Self::ControlEnd(control) => {
                let margin = rem * 0.5;
                let gap = control_gap(rem);
                let below = control.bottom() + gap;
                let top = if below + extent.height <= viewport.bottom() - margin {
                    below
                } else {
                    control.top() - gap - extent.height
                };
                let left = if matches!(self, Self::ControlEnd(_)) {
                    control.right() - extent.width
                } else {
                    control.left()
                };
                (point(left, top), control.center(), margin)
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
    opacity: f32,
    scrim: Option<Hsla>,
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
        Entrance::for_opening(key, self.state.animations.floating, w, cx)
    }
}

impl Entrance {
    pub(super) fn for_opening(
        key: impl Into<ElementId>,
        enabled: bool,
        w: &mut Window,
        cx: &App,
    ) -> Self {
        let now = cx.background_executor().now();
        w.with_global_id(key.into(), |id, w| {
            w.with_element_state(id, |previous: Option<EntranceClock>, w| {
                let start = previous
                    .map_or(Some(now), |clock| clock.0)
                    .filter(|&t| enabled && now.duration_since(t) < ENTRANCE_DURATION);
                let opacity = start.map_or(1., |t| {
                    w.request_animation_frame();
                    entrance_progress(now.duration_since(t))
                });
                (
                    Entrance {
                        opacity,
                        scrim: None,
                        scale: 0.97 + 0.03 * opacity,
                    },
                    EntranceClock(start),
                )
            })
        })
    }
}

// GPUI clips to rectangles. Sample the rounded outline at device pixel
// centers so even a large, zoomed corner keeps its full exterior blur.
struct PanelMask {
    panel: Bounds<Pixels>,
    rows: Vec<Bounds<Pixels>>,
}

fn corner_inset(radius: Pixels, depth: Pixels) -> Pixels {
    let r = f32::from(radius);
    let d = f32::from(depth).clamp(0., r);
    px(r - (d * (2. * r - d)).sqrt())
}

impl PanelMask {
    fn new(panel: Bounds<Pixels>, corners: Corners<Pixels>, scale: f32) -> Self {
        let mut rows = Vec::new();
        let top = panel.top() + corners.top_left.max(corners.top_right);
        let bottom = panel.bottom() - corners.bottom_left.max(corners.bottom_right);
        rows.push(Bounds::from_corners(
            point(panel.left(), top),
            point(panel.right(), bottom),
        ));
        for (start, end, left, right, edge) in [
            (
                panel.top(),
                top,
                corners.top_left,
                corners.top_right,
                panel.top(),
            ),
            (
                bottom,
                panel.bottom(),
                corners.bottom_left,
                corners.bottom_right,
                panel.bottom(),
            ),
        ] {
            let first = f32::from(start * scale).floor() as i32;
            let last = f32::from(end * scale).ceil() as i32;
            for i in first..last {
                let y = px(i as f32) / scale;
                let depth = (y + px(0.5) / scale - edge).abs();
                rows.push(Bounds::from_corners(
                    point(panel.left() + corner_inset(left, depth), start.max(y)),
                    point(
                        panel.right() - corner_inset(right, depth),
                        end.min(y + px(1.) / scale),
                    ),
                ));
            }
        }
        Self { panel, rows }
    }

    // GPUI culls shadows by their unblurred bounds. Reach just inside each
    // layer's footprint, including negative spreads, without moving the blur.
    fn regions(&self, viewport: Bounds<Pixels>, shadow: Option<&BoxShadow>) -> Vec<Bounds<Pixels>> {
        let panel = self.panel;
        let interior = shadow.map_or(panel, |layer| {
            let footprint = (panel + layer.offset).dilate(layer.spread_radius);
            panel.intersect(&footprint.inset(px(0.01)))
        });
        if interior.is_empty() {
            return vec![viewport];
        }
        let mut regions = Vec::with_capacity(2 + 2 * self.rows.len());
        regions.push(Bounds::from_corners(
            viewport.origin,
            point(viewport.right(), interior.top()),
        ));
        regions.push(Bounds::from_corners(
            point(viewport.left(), interior.bottom()),
            viewport.bottom_right(),
        ));
        for row in &self.rows {
            let strip = row.intersect(&interior);
            if strip.size.height <= px(0.) {
                continue;
            }
            regions.push(Bounds::from_corners(
                point(viewport.left(), strip.top()),
                point(strip.left(), strip.bottom()),
            ));
            regions.push(Bounds::from_corners(
                point(strip.right(), strip.top()),
                point(viewport.right(), strip.bottom()),
            ));
        }
        regions
    }
}

// A scrolling highlight can pass through the curved ends of its rectangular clip.
pub(super) fn paint_panel_highlight(quad: PaintQuad, corners: Corners<Pixels>, w: &mut Window) {
    let panel = w.content_mask().bounds;
    if !panel.intersects(&quad.bounds) {
        return;
    }
    if quad.bounds.top() >= panel.top() + corners.top_left.max(corners.top_right)
        && quad.bounds.bottom() <= panel.bottom() - corners.bottom_left.max(corners.bottom_right)
    {
        w.paint_quad(quad);
        return;
    }
    for bounds in PanelMask::new(panel, corners, w.scale_factor()).rows {
        if bounds.intersects(&quad.bounds) {
            w.with_content_mask(Some(ContentMask { bounds }), |w| w.paint_quad(quad.clone()));
        }
    }
}

// GPUI multiplies each draw's alpha separately. Paint the scrim and shadow
// outside the translucent panel, using the same geometry as its background.
struct Backdrop {
    corners: Corners<AbsoluteLength>,
    shadows: Vec<BoxShadow>,
    scrim: Option<Hsla>,
}

impl Backdrop {
    fn take(style: &mut StyleRefinement, scrim: Option<Hsla>) -> Self {
        Self {
            corners: Corners::default().refined(style.corner_radii.clone()),
            shadows: style.box_shadow.take().unwrap_or_default(),
            scrim,
        }
    }

    fn paint(&self, bounds: Bounds<Pixels>, opacity: f32, w: &mut Window) {
        if opacity <= 0. {
            return;
        }
        let viewport = w.content_mask().bounds;
        let corners = self
            .corners
            .to_pixels(w.rem_size())
            .clamp_radii_for_quad_size(bounds.size);
        if opacity >= 1. {
            if let Some(color) = self.scrim {
                w.paint_quad(fill(viewport, color));
            }
            w.paint_shadows(bounds, corners, &self.shadows);
            return;
        }
        let mask = PanelMask::new(bounds, corners, w.scale_factor());
        if let Some(color) = self.scrim {
            for region in mask.regions(viewport, None) {
                w.paint_quad(fill(region, color));
            }
        }
        for shadow in &self.shadows {
            for region in mask.regions(viewport, Some(shadow)) {
                w.with_content_mask(Some(ContentMask { bounds: region }), |w| {
                    w.paint_shadows(bounds, corners, std::slice::from_ref(shadow));
                });
            }
        }
    }
}

impl Entrance {
    pub fn with_scrim(self, color: Hsla) -> Self {
        Self {
            scrim: Some(color),
            ..self
        }
    }

    // Keep the backdrop outside the panel's scrolling and overflow masks.
    // A split submenu uses one surface per section but fades as a unit.
    pub fn surface(self, mut panel: impl Styled + IntoElement + 'static) -> Div {
        let backdrop = Backdrop::take(panel.style(), self.scrim);
        let layer = canvas(
            |_, _, _| (),
            move |bounds, _, w, _| backdrop.paint(bounds, self.opacity, w),
        )
        .absolute()
        .inset_0();
        column()
            .relative()
            .flex_shrink_0()
            .child(layer)
            .child(panel)
    }

    pub fn fade(self, mut panel: impl Styled + IntoElement + 'static) -> AnyElement {
        if panel.style().box_shadow.is_none() && self.scrim.is_none() {
            return panel.opacity(self.opacity).into_any_element();
        }
        self.surface(panel).opacity(self.opacity).into_any_element()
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
                let mut panel = self.fade(panel);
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
    use super::{Backdrop, Elevation, PanelMask, Placement, entrance_progress};
    use crate::zoom::{Zoom, dp};
    use gpui::{Bounds, Corners, Pixels, Point, StyleRefinement, Styled, point, px, size};
    use std::time::Duration;

    // Bounds::contains includes both edges. Sample at device pixel centers
    // so a shared edge between two adjacent strips is counted only once.
    fn pixel_center(at: Point<Pixels>) -> Point<Pixels> {
        at.map(|v| ((v * 2.).floor() + px(0.5)) / 2.)
    }

    #[test]
    fn picker_backdrop_skips_the_interior_and_covers_the_exterior_once() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        for height in [36., 320.] {
            let panel = Bounds::new(point(px(80.), px(64.)), size(px(540.), px(height)));
            let radius = px(20.).min(panel.size.height / 2.);
            let regions = PanelMask::new(panel, Corners::all(radius), 2.).regions(viewport, None);
            let coverage = |x, y| {
                let at = pixel_center(point(px(x), px(y)));
                regions.iter().filter(|r| r.contains(&at)).count()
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
    fn backdrop_uses_the_panel_style_without_leaving_a_second_shadow() {
        let shadows = Elevation::Dialog.shadows(Zoom::default());
        let mut style = StyleRefinement::default()
            .rounded_t(dp(24.))
            .rounded_b(dp(8.))
            .shadow(shadows.clone());
        let backdrop = Backdrop::take(&mut style, Some(gpui::black()));
        assert!(style.box_shadow.is_none());
        assert_eq!(backdrop.shadows, shadows);
        assert_eq!(backdrop.scrim, Some(gpui::black()));
        let corners = backdrop.corners.to_pixels(px(20.));
        assert_eq!(corners.top_left, px(30.));
        assert_eq!(corners.bottom_right, px(10.));

        let mut pill = StyleRefinement::default().rounded_full().shadow_md();
        let tooltip_shadows = pill.box_shadow.clone().unwrap();
        let backdrop = Backdrop::take(&mut pill, None);
        assert_eq!(backdrop.shadows, tooltip_shadows);
        let corners = backdrop
            .corners
            .to_pixels(px(16.))
            .clamp_radii_for_quad_size(size(px(96.), px(34.)));
        assert_eq!(corners, Corners::all(px(17.)));
    }

    #[test]
    fn each_shadow_layer_keeps_its_exterior_during_entry() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        let zoom = Zoom::default().stepped(1);
        for (radius, layers) in [
            (
                6.,
                StyleRefinement::default().shadow_md().box_shadow.unwrap(),
            ),
            (16., Elevation::Floating.shadows(zoom)),
            (17., Elevation::Menu.shadows(zoom)),
            (28., Elevation::Dialog.shadows(zoom)),
        ] {
            for ms in [1, 25, 75, 149] {
                let scale = 0.97 + 0.03 * entrance_progress(Duration::from_millis(ms));
                let panel = Bounds::new(
                    point(px(48.12), px(32.16)),
                    size(px(192.) * scale, px(2. * radius) * scale),
                );
                let center = panel.center();
                let radius = panel.size.height / 2.;
                let mask = PanelMask::new(panel, Corners::all(radius), 2.);
                for layer in &layers {
                    let footprint = (panel + layer.offset).dilate(layer.spread_radius);
                    let regions = mask.regions(viewport, Some(layer));
                    assert!(regions.iter().all(|r| !r.contains(&center)));
                    // GPUI discards clips outside the unblurred shadow.
                    let coverage = |at| {
                        regions
                            .iter()
                            .filter(|r| r.contains(&at) && !r.intersect(&footprint).is_empty())
                            .count()
                    };
                    for outside in [
                        point(center.x, panel.top() - px(1.)),
                        point(center.x, panel.bottom() + px(1.)),
                        point(panel.left() - px(1.), center.y),
                        point(panel.right() + px(1.), center.y),
                    ] {
                        assert_eq!(
                            coverage(pixel_center(outside)),
                            1,
                            "at {outside:?} after {ms} ms"
                        );
                    }
                    // Check the closest exterior pixel on each scanline of the cap.
                    let cap = point(panel.left() + radius, center.y);
                    for row in 0..(f32::from(panel.size.height) * 2.) as usize {
                        let y = px(32.25 + row as f32 / 2.);
                        let dy = f32::from(y - cap.y);
                        let dx = (f32::from(radius).powi(2) - dy * dy).sqrt();
                        let x = ((cap.x - px(dx)) * 2. - px(0.5)).floor() / 2. + px(0.25);
                        assert_eq!(coverage(point(x, y)), 1, "at {x:?}, {y:?} after {ms} ms");
                    }
                }
            }
        }
    }

    #[test]
    fn menu_shadow_mask_follows_both_ends_of_each_section_during_entry() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(850.), px(760.)));
        for (top, bottom) in [(12., 12.), (16., 16.), (16., 8.), (8., 16.)] {
            for zoom in [0.75, 1., 1.25, 2.] {
                for ms in [1, 25, 75, 149] {
                    let progress = entrance_progress(Duration::from_millis(ms));
                    let unit = px(zoom * (0.97 + 0.03 * progress));
                    let panel = Bounds::new(point(px(80.), px(64.)), size(unit * 192., unit * 48.));
                    let corners = Corners {
                        top_left: unit * top,
                        top_right: unit * top,
                        bottom_left: unit * bottom,
                        bottom_right: unit * bottom,
                    };
                    let regions = PanelMask::new(panel, corners, 2.).regions(viewport, None);
                    let masked = |at| regions.iter().all(|r| !r.contains(&at));
                    assert!(masked(panel.center()));
                    // Check the curve on each side of the 12 dp dropdown radius.
                    for (distance, radius) in [(2.8, 8.), (4.1, 12.)] {
                        let offset = point(unit * distance, unit * distance);
                        assert_eq!(masked(panel.origin + offset), top <= radius);
                        assert_eq!(masked(panel.bottom_right() - offset), bottom <= radius);
                    }
                }
            }
        }
    }

    #[test]
    fn floating_shadows_scale_with_the_panel() {
        let zoom = Zoom::default().stepped(1);
        for (level, key_blur, offset, blur, spread) in [
            (Elevation::Floating, 1., 2., 3., 2.),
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
