//! An overlay painted after the scrollable child, outside its scrolling coordinate space.
use super::*;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

enum Target {
    Container(ScrollHandle),
    Document(ListState),
}

const THUMB_WIDTH: f32 = 6.;
const HIT_MARGIN: f32 = 3.;
const HIT_WIDTH: f32 = THUMB_WIDTH + HIT_MARGIN * 2.;
const EDGE_INSET: f32 = 1.;
pub(super) const SIDEBAR_GUTTER: f32 = THUMB_WIDTH + 2. * EDGE_INSET;

#[derive(Clone, Copy)]
pub(super) enum TrackStyle {
    Flush,
    RoundedBottom(f32),
    Rounded(f32),
    DiffGutter { window_edge: Pixels },
}

impl TrackStyle {
    pub(super) fn scrollbar(
        self,
        id: &'static str,
        handle: &ScrollHandle,
        p: Palette,
    ) -> impl IntoElement {
        overlay(id.into(), Target::Container(handle.clone()), self, p)
    }

    fn insets(self, scale: f32) -> (Pixels, Pixels) {
        match self {
            Self::Flush | Self::DiffGutter { .. } => (px(0.), px(0.)),
            Self::RoundedBottom(radius) => (px(0.), px(radius) * scale),
            Self::Rounded(radius) => (px(radius) * scale, px(radius) * scale),
        }
    }
}

// Anchor the thumb at the divider. Only the wider drag target extends into row padding.
pub(super) fn sidebar(id: &'static str, handle: &ScrollHandle, p: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(dp(-SIDEBAR_GUTTER))
        .w(dp(SIDEBAR_GUTTER))
        .debug_selector(move || id.into())
        .child(TrackStyle::Flush.scrollbar(id, handle, p))
}

pub(super) fn document(id: impl Into<ElementId>, list: &ListState, p: Palette) -> impl IntoElement {
    overlay(
        id.into(),
        Target::Document(list.clone()),
        TrackStyle::RoundedBottom(CARD_RADIUS),
        p,
    )
}

pub(super) fn diff_gutter(list: &ListState, p: Palette, w: &Window) -> impl IntoElement {
    // AppKit draws the window frame over the outermost point of the content.
    // Its thickness is independent of the viewer's zoom.
    let frame = if cfg!(target_os = "macos") && !w.is_fullscreen() {
        px(1.)
    } else {
        px(0.)
    };
    overlay(
        "diff-bar".into(),
        Target::Document(list.clone()),
        TrackStyle::DiffGutter {
            window_edge: w.viewport_size().width - frame,
        },
        p,
    )
}

#[derive(Clone, Copy)]
struct Extent {
    position: f32,
    visible: f32,
}

impl Extent {
    fn new(start: f32, visible: f32, total: f32) -> Option<Self> {
        (visible > 0. && total > visible).then(|| Self {
            position: (start / (total - visible)).clamp(0., 1.),
            visible: visible / total,
        })
    }

    // Unmeasured rows have zero pixel height in GPUI. Count the visible fractions
    // of the first and last rows instead of asking for the measured scroll range.
    fn document(list: &ListState) -> Option<Self> {
        let viewport = list.viewport_bounds();
        let top = list.logical_scroll_top();
        let count = list.item_count();
        let height = list.bounds_for_item(top.item_ix)?.size.height.max(px(1.));
        let start = top.item_ix as f32 + top.offset_in_item / height;
        let mut end = start;
        for i in top.item_ix..count {
            let Some(row) = list.bounds_for_item(i) else {
                break;
            };
            if row.bottom() >= viewport.bottom() {
                end = i as f32
                    + ((viewport.bottom() - row.top()) / row.size.height.max(px(1.))).clamp(0., 1.);
                break;
            }
            end = (i + 1) as f32;
        }
        Self::new(start, end - start, count as f32)
    }
}

impl Target {
    fn extent(&self) -> Option<Extent> {
        match self {
            Self::Container(handle) => {
                let height = handle.bounds().size.height;
                Extent::new(
                    (-handle.offset().y).into(),
                    height.into(),
                    (height + handle.max_offset().height).into(),
                )
            }
            Self::Document(list) => Extent::document(list),
        }
    }

    fn seek(&self, extent: Extent) {
        match self {
            Self::Container(handle) => {
                let y = -handle.max_offset().height * extent.position;
                handle.set_offset(point(handle.offset().x, y));
            }
            Self::Document(list) => {
                let count = list.item_count();
                let start = count as f32 * (1. - extent.visible) * extent.position;
                // An offset just past the last item lets the list fill upward
                // using the real heights, including a tall final wrapped line.
                let item_ix = if extent.position >= 1. {
                    count
                } else {
                    start as usize
                };
                let offset_in_item = list
                    .bounds_for_item(item_ix)
                    .map_or(px(0.), |b| b.size.height * start.fract());
                list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item,
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    grab: f32,
    extent: Extent,
}

const IDLE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default)]
struct State {
    offset: Option<(usize, Pixels)>,
    fade_at: Option<Instant>,
    hovered: bool,
    timer_pending: bool,
    drag: Option<Drag>,
    was_dragging: bool,
}

impl State {
    fn hover(&mut self, hovered: bool, now: Instant) -> bool {
        if self.hovered == hovered || self.fade_at.is_none() {
            return false;
        }
        self.hovered = hovered;
        if !hovered {
            self.fade_at = Some(now + IDLE);
        }
        true
    }

    fn opacity(&mut self, offset: (usize, Pixels), now: Instant) -> f32 {
        let moved = self.offset.replace(offset).is_some_and(|old| old != offset);
        if moved || self.was_dragging {
            self.fade_at = Some(now + IDLE);
        }
        self.was_dragging = self.drag.is_some();
        if self.was_dragging || self.hovered {
            return 1.;
        }
        let opacity = self
            .fade_at
            .map_or(0., |start| 1. - crate::motion::fade_progress(start, now));
        if opacity == 0. {
            self.fade_at = None;
        }
        opacity
    }
}

// Sleep during the idle interval. Momentum updates the deadline without starting
// more tasks or requesting redraws until the fade begins.
fn wake_for_fade(state: &Rc<Cell<State>>, view: EntityId, cx: &mut App) {
    let current = state.get();
    if current.timer_pending || current.drag.is_some() || current.hovered {
        return;
    }
    let Some(deadline) = current.fade_at else {
        return;
    };
    let executor = cx.background_executor().clone();
    if deadline <= executor.now() {
        return;
    }
    state.set(State {
        timer_pending: true,
        ..current
    });
    let weak = Rc::downgrade(state);
    cx.spawn(async move |cx| {
        let mut next = deadline;
        loop {
            executor
                .timer(next.saturating_duration_since(executor.now()))
                .await;
            let Some(state) = weak.upgrade() else { return };
            let current = state.get();
            if let Some(later) = current.fade_at
                && later > executor.now()
            {
                next = later;
                continue;
            }
            state.set(State {
                timer_pending: false,
                ..current
            });
            let _ = cx.update(|cx| cx.notify(view));
            break;
        }
    })
    .detach();
}

#[derive(Clone, Copy)]
struct Track {
    top: Pixels,
    travel: Pixels,
    thumb: Bounds<Pixels>,
    hit: Bounds<Pixels>,
}

impl Track {
    fn new(bounds: Bounds<Pixels>, extent: Extent, scale: f32, style: TrackStyle) -> Option<Self> {
        let margin = px(HIT_MARGIN) * scale;
        let (top_inset, bottom_inset) = style.insets(scale);
        let top = bounds.top() + top_inset;
        let length = bounds.size.height - top_inset - bottom_inset;
        let width = px(THUMB_WIDTH) * scale;
        if length <= width {
            return None;
        }
        let height = (length * extent.visible).max((px(30.) * scale).min(length * 0.75));
        let travel = length - height;
        let (left, hit_width) = match style {
            // Edge scrollbars extend their drag target inward over row padding.
            TrackStyle::Rounded(_) | TrackStyle::RoundedBottom(_) | TrackStyle::Flush => (
                bounds.right() - width - px(EDGE_INSET) * scale,
                px(HIT_WIDTH) * scale,
            ),
            TrackStyle::DiffGutter { window_edge } => {
                let right = bounds.right().min(window_edge);
                ((bounds.left() + right - width) * 0.5, bounds.size.width)
            }
        };
        let origin = point(left, top + travel * extent.position);
        let hit = Bounds::from_corners(
            point(
                bounds.right() - hit_width,
                (origin.y - margin).max(bounds.top()),
            ),
            point(
                bounds.right(),
                (origin.y + height + margin).min(bounds.bottom()),
            ),
        );
        Some(Self {
            top,
            travel,
            thumb: Bounds::new(origin, size(width, height)),
            hit,
        })
    }

    fn position(self, y: Pixels, grab: f32) -> f32 {
        ((y - self.top - self.thumb.size.height * grab) / self.travel.max(px(0.1))).clamp(0., 1.)
    }
}

struct Thumb {
    track: Track,
    extent: Extent,
    hit: Hitbox,
}

impl Thumb {
    fn layout(
        bounds: Bounds<Pixels>,
        state: State,
        target: &Target,
        style: TrackStyle,
        w: &mut Window,
    ) -> Option<Self> {
        // Keep the thumb size stable while new, potentially wrapped rows come into view.
        let extent = state.drag.map(|d| d.extent).or_else(|| target.extent())?;
        let scale = w.rem_size() / px(16.);
        // A docked sidebar can push the file's right edge out of the window.
        // Keep both the thumb and its drag target against the visible edge.
        let bounds = match target {
            Target::Document(_) => bounds.intersect(&w.content_mask().bounds),
            Target::Container(_) => bounds,
        };
        let track = Track::new(bounds, extent, scale, style)?;
        let hit = w.insert_hitbox(track.hit, HitboxBehavior::BlockMouseExceptScroll);
        Some(Self { track, extent, hit })
    }

    fn paint(&self, opacity: f32, dragging: bool, p: Palette, w: &mut Window) {
        let color = p.scrollbar_thumb(dragging).opacity(opacity);
        let thumb = self.track.thumb;
        w.paint_quad(fill(thumb, color).corner_radii(thumb.size.width * 0.5));
    }

    fn listen_for_pointer(self, state: Rc<Cell<State>>, w: &mut Window) {
        let view = w.current_view();
        let hit = self.hit;
        let thumb = self.track.thumb;
        w.set_cursor_style(CursorStyle::Arrow, &hit);
        let hover_state = state.clone();
        let hover_hit = hit.clone();
        w.on_mouse_event(move |_: &MouseMoveEvent, phase, w, cx| {
            if phase.capture() {
                let mut current = hover_state.get();
                if current.hover(hover_hit.is_hovered(w), cx.background_executor().now()) {
                    hover_state.set(current);
                    cx.notify(view);
                }
            }
        });
        w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
            if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(w) {
                let grab = ((e.position.y - thumb.top()) / thumb.size.height).clamp(0., 1.);
                state.set(State {
                    drag: Some(Drag {
                        grab,
                        extent: self.extent,
                    }),
                    ..state.get()
                });
                cx.stop_propagation();
                cx.notify(view);
            }
        });
    }
}

fn overlay(id: ElementId, target: Target, style: TrackStyle, p: Palette) -> impl IntoElement {
    canvas(
        move |bounds, w, cx| {
            let state = w.use_keyed_state(id, cx, |_, _| Rc::new(Cell::new(State::default())));
            let state = state.read(cx).clone();
            let offset = match &target {
                Target::Container(handle) => (0, handle.offset().y),
                Target::Document(list) => {
                    let top = list.logical_scroll_top();
                    (top.item_ix, top.offset_in_item)
                }
            };
            let mut current = state.get();
            let opacity = current.opacity(offset, cx.background_executor().now());
            state.set(current);
            if opacity <= 0. {
                return None;
            }
            let Some(thumb) = Thumb::layout(bounds, current, &target, style, w) else {
                state.set(State {
                    offset: Some(offset),
                    ..Default::default()
                });
                return None;
            };
            Some((state, target, opacity, thumb))
        },
        move |_, frame, w, cx| {
            let Some((state, target, opacity, thumb)) = frame else {
                return;
            };
            let track = thumb.track;
            // The thumb can also move under a stationary pointer during momentum scrolling.
            let mut current = state.get();
            let changed = current.hover(thumb.hit.is_hovered(w), cx.background_executor().now());
            state.set(current);
            wake_for_fade(&state, w.current_view(), cx);
            let held = current.hovered || current.drag.is_some();
            thumb.paint(
                if held || changed { 1. } else { opacity },
                current.drag.is_some(),
                p,
                w,
            );
            thumb.listen_for_pointer(state.clone(), w);
            if !held && (opacity < 1. || !state.get().timer_pending) {
                w.request_animation_frame();
            }
            track_pointer(state, target, track, w);
        },
    )
    .absolute()
    .inset_0()
}

fn track_pointer(state: Rc<Cell<State>>, target: Target, track: Track, w: &mut Window) {
    let view = w.current_view();
    let moving = state.clone();
    w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
        if !phase.capture() {
            return;
        }
        let mut current = moving.get();
        if let Some(mut drag) = current.drag {
            if e.pressed_button == Some(MouseButton::Left) {
                drag.extent.position = track.position(e.position.y, drag.grab);
                target.seek(drag.extent);
                current.drag = Some(drag);
                cx.stop_propagation();
            } else {
                current.drag = None;
            }
            moving.set(current);
            cx.notify(view);
        }
    });
    w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        let mut current = state.get();
        if phase.capture() && e.button == MouseButton::Left && current.drag.take().is_some() {
            state.set(current);
            cx.stop_propagation();
            cx.notify(view);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        Bounds, CARD_RADIUS, Drag, Extent, Instant, POPUP_RADIUS, State, Track, TrackStyle, point,
        px, size,
    };
    use std::time::Duration;

    #[test]
    fn thumb_opacity_tracks_local_text_and_fade() {
        use crate::theme::{Palette, THEMES};
        use gpui::{Hsla, rgb};
        for &name in THEMES {
            let palette = Palette::new(name, false);
            for p in [palette, palette.for_dialog()] {
                let text = Hsla::from(rgb(p.text));
                assert_eq!(p.scrollbar_thumb(false), text.opacity(0.25));
                assert_eq!(p.scrollbar_thumb(true), text.opacity(0.35));
                assert_eq!(p.scrollbar_thumb(false).opacity(0.5), text.opacity(0.125));
                assert_eq!(p.scrollbar_thumb(false).opacity(0.).a, 0.);
            }
        }
    }

    #[test]
    fn scrolling_restarts_idle_and_drag_holds_visibility() {
        let mut s = State::default();
        let t = Instant::now();
        let at = |millis| t + Duration::from_millis(millis);
        let one = (1, px(0.));
        let two = (2, px(1.));
        assert_eq!(s.opacity(one, t), 0.);
        assert_eq!(s.opacity(one, at(20)), 0.);
        assert_eq!(s.opacity(two, at(50)), 1.);
        assert_eq!(s.opacity(two, at(1050)), 1.);
        assert_eq!(s.opacity(two, at(1125)), 0.5);
        assert_eq!(s.opacity(one, at(1130)), 1.);
        s.drag = Some(Drag {
            grab: 0.5,
            extent: Extent::new(0., 10., 100.).unwrap(),
        });
        assert_eq!(s.opacity(one, at(1600)), 1.);
        s.drag = None;
        assert_eq!(s.opacity(one, at(1700)), 1.);
        assert_eq!(s.opacity(one, at(2700)), 1.);
        assert_eq!(s.opacity(one, at(2850)), 0.);
    }

    #[test]
    fn leaving_a_visible_thumb_restarts_idle_even_mid_fade() {
        let mut s = State::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let offset = (1, px(0.));
        assert!(!s.hover(true, start));
        s.opacity((0, px(0.)), start);
        s.opacity(offset, start);
        s.hover(true, at(400));
        s.hover(false, at(900));
        assert_eq!(s.opacity(offset, at(1900)), 1.);
        assert_eq!(s.opacity(offset, at(1975)), 0.5);
        s.hover(true, at(1975));
        assert_eq!(s.opacity(offset, at(3300)), 1.);
        s.hover(false, at(3300));
        assert_eq!(s.opacity(offset, at(4300)), 1.);
        assert_eq!(s.opacity(offset, at(4375)), 0.5);
        assert_eq!(s.opacity(offset, at(4450)), 0.);
        assert!(!s.hover(true, at(4451)));
    }

    #[test]
    fn edge_thumbs_clear_rows_and_leave_the_diff_gutter_centered() {
        for scale in [0.75, 0.85, 1., 1.1, 1.25, 1.4, 1.5, 1.75, 2.] {
            let near = |a: gpui::Pixels, b: gpui::Pixels| {
                assert!((a - b).abs() < px(0.001), "{a:?} != {b:?}")
            };
            let panel = Bounds::new(
                point(px(8.), px(10.)),
                size(px(380.) * scale, px(300.) * scale),
            );
            // Layout snaps the gutter edges to device pixels at fractional zoom.
            let gutter = Bounds::new(
                panel.origin,
                size((px(12.) * scale).round(), panel.size.height),
            );
            let sidebar = Bounds::new(
                panel.origin,
                size(px(super::SIDEBAR_GUTTER) * scale, panel.size.height),
            );
            for offset in [0., 400., 800.] {
                let extent = Extent::new(offset, 200., 1000.).unwrap();
                for bounds in [panel, sidebar] {
                    let track = Track::new(bounds, extent, scale, TrackStyle::Flush).unwrap();
                    near(track.thumb.size.width, px(6.) * scale);
                    near(bounds.right() - track.thumb.right(), px(1.) * scale);
                    near(
                        track.thumb.left() - (bounds.right() - px(8.) * scale),
                        px(1.) * scale,
                    );
                    near(track.hit.right(), bounds.right());
                    near(track.hit.size.width, px(12.) * scale);
                    near(track.top, bounds.top());
                }
                for (window_edge, visible_right) in [
                    (gutter.right() - px(1.), gutter.right() - px(1.)), // windowed
                    (gutter.right(), gutter.right()),                   // full screen
                    (panel.right(), gutter.right()),                    // docked panel
                ] {
                    let style = TrackStyle::DiffGutter { window_edge };
                    let diff = Track::new(gutter, extent, scale, style).unwrap();
                    near(
                        diff.thumb.left() - gutter.left(),
                        visible_right - diff.thumb.right(),
                    );
                    near(diff.thumb.size.width, px(6.) * scale);
                    near(diff.hit.left(), gutter.left());
                    near(diff.hit.right(), gutter.right());
                }
            }
        }
    }

    #[test]
    fn flush_thumbs_and_drag_targets_reach_both_edges() {
        for scale in [0.75, 0.85, 1., 1.25, 2.] {
            let bounds = Bounds::new(
                point(px(8.), px(50.)),
                size(px(super::SIDEBAR_GUTTER) * scale, px(237.)),
            );
            let track = |offset| {
                let extent = Extent::new(offset, 237., 637.).unwrap();
                Track::new(bounds, extent, scale, TrackStyle::Flush).unwrap()
            };
            let start = track(0.);
            let end = track(400.);
            assert_eq!(start.thumb.top(), bounds.top());
            assert_eq!(start.hit.top(), bounds.top());
            assert!((end.thumb.bottom() - bounds.bottom()).abs() < px(0.001));
            assert_eq!(end.hit.bottom(), bounds.bottom());
            assert_eq!(start.position(bounds.top(), 0.), 0.);
            assert_eq!(start.position(bounds.bottom(), 1.), 1.);
        }
    }

    #[test]
    fn tracks_leave_only_the_clearance_required_by_each_corner() {
        let bounds = Bounds::new(point(px(8.), px(50.)), size(px(380.), px(300.)));
        for scale in [0.75, 0.97, 1., 1.25, 2.] {
            for (style, top, bottom) in [
                (
                    TrackStyle::DiffGutter {
                        window_edge: bounds.right(),
                    },
                    0.,
                    0.,
                ),
                (TrackStyle::RoundedBottom(CARD_RADIUS), 0., CARD_RADIUS),
                (TrackStyle::RoundedBottom(POPUP_RADIUS), 0., POPUP_RADIUS),
                (TrackStyle::Rounded(12.), 12., 12.),
                (TrackStyle::Rounded(16.), 16., 16.),
                (
                    TrackStyle::Rounded(POPUP_RADIUS),
                    POPUP_RADIUS,
                    POPUP_RADIUS,
                ),
            ] {
                let track = |offset| {
                    let extent = Extent::new(offset, 200., 1000.).unwrap();
                    Track::new(bounds, extent, scale, style).unwrap()
                };
                let start = track(0.);
                let end = track(800.);
                assert_eq!(start.thumb.top(), bounds.top() + px(top) * scale);
                let limit = bounds.bottom() - px(bottom) * scale;
                assert!((end.thumb.bottom() - limit).abs() < px(0.001));
                assert!((start.position(end.thumb.center().y, 0.5) - 1.).abs() < 0.001);
            }
        }
    }

    #[test]
    fn tiny_panels_do_not_paint_a_thumb_across_the_corners() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(120.), px(22.)));
        let extent = Extent::new(0., 22., 100.).unwrap();
        assert!(Track::new(bounds, extent, 1., TrackStyle::Rounded(12.)).is_none());
    }

    #[test]
    fn thumb_scales_and_maps_the_whole_track() {
        assert!(Extent::new(0., 120., 120.).is_none());
        for height in [60., 310., 680.] {
            let bounds = Bounds::new(point(px(8.), px(10.)), size(px(330.), px(height)));
            let track = Track::new(
                bounds,
                Extent::new(49995., 10., 100000.).unwrap(),
                1.,
                TrackStyle::Flush,
            )
            .unwrap();
            assert_eq!(track.position(bounds.top(), 0.5), 0.);
            assert!((track.position(bounds.center().y, 0.5) - 0.5).abs() < 0.001);
            assert_eq!(track.position(bounds.bottom(), 0.5), 1.);
        }
    }
}

#[cfg(test)]
mod interaction {
    use super::{CARD_RADIUS, Palette, TrackStyle, document};
    use gpui::{
        Context, IntoElement, ListAlignment, ListState, MouseButton, Render, ScrollHandle, Window,
        div, list, point, prelude::*, px, size,
    };

    struct Viewports {
        list: ListState,
        scroll: ScrollHandle,
    }

    impl Render for Viewports {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Palette::new("GitHub Light", false);
            div()
                .size_full()
                .flex()
                .child(
                    div()
                        .w(px(240.))
                        .h_full()
                        .relative()
                        .child(
                            list(self.list.clone(), |i, _, _| {
                                div()
                                    .h(px(if i % 7 == 0 { 53. } else { 21. }))
                                    .into_any_element()
                            })
                            .size_full(),
                        )
                        .child(document("test-doc-bar", &self.list, p)),
                )
                .child(
                    div()
                        .w(px(240.))
                        .h_full()
                        .relative()
                        .child(
                            div()
                                .id("ordinary")
                                .size_full()
                                .track_scroll(&self.scroll)
                                .overflow_y_scroll()
                                .child(div().h(px(4000.))),
                        )
                        .child(TrackStyle::RoundedBottom(CARD_RADIUS).scrollbar(
                            "test-bar",
                            &self.scroll,
                            p,
                        )),
                )
        }
    }

    #[gpui::test]
    fn drag_reaches_unmeasured_rows_and_scrollable_panels(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Viewports {
            list: ListState::new(100_000, ListAlignment::Top, px(80.)),
            scroll: ScrollHandle::new(),
        });
        let height = 360.;
        cx.simulate_resize(size(px(500.), px(height)));
        cx.run_until_parked();
        let track_center = (height - CARD_RADIUS) * 0.5;
        for edge in [240., 480.] {
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: point(px(edge - 100.), px(100.)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-14.))),
                ..Default::default()
            });
            cx.run_until_parked();
            // Exercise both the visible thumb and its inward drag margin.
            let at = |y| point(px(edge - if edge == 240. { 2. } else { 11. }), px(y));
            cx.simulate_mouse_move(point(px(edge - 100.), px(100.)), None, Default::default());
            cx.run_until_parked();
            cx.simulate_mouse_move(at(17.), None, Default::default());
            cx.run_until_parked();
            cx.simulate_mouse_down(at(17.), MouseButton::Left, Default::default());
            cx.simulate_mouse_move(
                at(track_center),
                Some(MouseButton::Left),
                Default::default(),
            );
            cx.run_until_parked();
            cx.update(|_, cx| {
                let v = view.read(cx);
                if edge == 240. {
                    let offset = v.list.logical_scroll_top();
                    assert!((47000..53000).contains(&offset.item_ix), "{offset:?}");
                } else {
                    assert!(v.scroll.offset().y < px(-1500.));
                }
            });
            let end = point(px(edge + 12.), px(390.));
            cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            cx.run_until_parked();
        }
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.list.logical_scroll_top().item_ix > 99_975);
            assert_eq!(v.list.viewport_bounds().size.width, px(240.));
            assert_eq!(-v.scroll.offset().y, v.scroll.max_offset().height);
        });
    }
}
