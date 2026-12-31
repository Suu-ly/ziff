mod blame;
use super::*;
pub(super) use blame::with_blame;
use popup_ui::{Entrance, WrappedText};
use std::{
    cell::{OnceCell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

const FIRST_DELAY: Duration = Duration::from_millis(500);
const GRACE_PERIOD: Duration = Duration::from_millis(150);
const MAX_TEXT_WIDTH: f32 = 480.;

/// Attach a plain text tooltip using the window's shared hover timing.
pub trait TooltipExt: Sized {
    fn hover_tooltip(self, text: impl Into<SharedString>) -> Self;
}

impl TooltipExt for Stateful<Div> {
    fn hover_tooltip(self, text: impl Into<SharedString>) -> Self {
        bind(
            self,
            Content::Text {
                text: text.into(),
                selector: None,
            },
        )
    }
}

pub(super) fn picker_tooltip(row: Stateful<Div>, text: String, selector: String) -> Stateful<Div> {
    bind(
        row,
        Content::Text {
            text: text.into(),
            selector: Some(selector),
        },
    )
}

#[derive(Clone, PartialEq)]
enum Content {
    Text {
        text: SharedString,
        selector: Option<String>,
    },
    Blame(blame::Blame),
}

// Keep the identity scoped to the control's GPUI element path. The marker
// participates in prepaint only. The control keeps its actual hitbox.
fn bind<T: InteractiveElement + ParentElement>(control: T, content: Content) -> T {
    let binding = Rc::new(OnceCell::new());
    let painted = binding.clone();
    let interactive = matches!(content, Content::Blame(_));
    let marker = canvas(
        move |bounds, w, cx| {
            let target = Target::for_element(content, w);
            target.register(bounds, w, cx);
            let _ = painted.set(target);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .when(interactive, |marker| marker.inset_0());
    control.child(marker).on_mouse_move(move |event, w, cx| {
        if event.pressed_button.is_none()
            && !cx.has_active_drag()
            && let Some(target) = binding.get()
        {
            target.enter(w, cx);
        }
    })
}

struct Target {
    content: Content,
    session: Rc<RefCell<Session>>,
}

// A keyboard shortcut can change the topmost interactive layer without a mouse event.
#[derive(Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    Workspace,
    Definitions,
    Picker(u64),
    GroupDialog,
    ContextMenu,
    Shortcuts,
    EditorWarning,
}

impl Scope {
    pub(super) fn current(viewer: &Viewer) -> Self {
        if viewer.editor_warning.is_some() {
            Self::EditorWarning
        } else if viewer.shortcut_panel.is_some() {
            Self::Shortcuts
        } else if viewer.diff_menu.is_some() || viewer.settings_menu.is_some() {
            Self::ContextMenu
        } else if viewer.group_dialog.is_some() {
            Self::GroupDialog
        } else if let Some(picker) = &viewer.picker
            && picker.kind.segment().is_none()
        {
            Self::Picker(picker.version.session)
        } else if viewer.definition_choices().is_some() {
            Self::Definitions
        } else {
            Self::Workspace
        }
    }
}

#[derive(Default)]
struct Session {
    claimed: bool,
    floating: bool,
    window_active: bool,
    scope: Scope,
    active: Weak<Target>,
    phase: Phase,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Waiting {
        _task: Task<()>,
    },
    Visible(Tip),
    Grace(Instant),
}

enum Tip {
    Text(AnyTooltip),
    Blame(blame::Popup),
}

// Use the empty element path for one session per window, even for cached
// subviews and controls supplied by an integration.
fn window_session(w: &mut Window) -> Rc<RefCell<Session>> {
    w.with_element_state(
        &GlobalElementId::default(),
        |old: Option<Rc<RefCell<Session>>>, _| {
            let session = old.unwrap_or_default();
            (session.clone(), session)
        },
    )
}

impl Target {
    fn for_element(content: Content, w: &mut Window) -> Rc<Self> {
        w.with_global_id("tooltip-target".into(), |id, w| {
            w.with_element_state(id, |old: Option<Rc<Self>>, w| {
                let target = old.filter(|t| t.content == content).unwrap_or_else(|| {
                    Rc::new(Self {
                        content,
                        session: window_session(w),
                    })
                });
                (target.clone(), target)
            })
        })
    }

    fn register(self: &Rc<Self>, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let session = self.session.borrow();
        if session.active.ptr_eq(&Rc::downgrade(self))
            && let Phase::Visible(tip) = &session.phase
        {
            match tip {
                Tip::Text(tip) => {
                    w.set_tooltip(tip.clone());
                }
                Tip::Blame(popup) => popup.draw(bounds, session.floating, w, cx),
            }
        }
    }

    fn enter(self: &Rc<Self>, w: &mut Window, cx: &mut App) {
        let mut session = self.session.borrow_mut();
        // Mouse moves bubble from the innermost control, e.g. the status
        // icon inside a file row. Leave unrelated mouse handlers alone.
        if std::mem::replace(&mut session.claimed, true) {
            return;
        }
        let target = Rc::downgrade(self);
        if session.active.ptr_eq(&target) {
            return;
        }
        let instant = session.can_switch(cx.background_executor().now());
        session.active = target;
        session.phase = if instant {
            w.refresh();
            Phase::Visible(self.tip(Opening::Instant, w, cx))
        } else {
            self.wait(w, cx)
        };
    }

    fn wait(self: &Rc<Self>, w: &Window, cx: &App) -> Phase {
        // Leaving this phase drops the task. A removed control must not be
        // kept alive by the timer or open a tooltip over its replacement.
        let target = Rc::downgrade(self);
        let executor = cx.background_executor();
        let reveal = executor.timer(FIRST_DELAY);
        let halfway = matches!(&self.content, Content::Blame(blame) if blame.needs_body())
            .then(|| executor.timer(FIRST_DELAY / 2));
        let task = w.spawn(cx, async move |cx| {
            // Start Git early without changing the reveal deadline. Keep the
            // same popup (and its pending read) if Git takes longer.
            let mut prepared = None;
            if let Some(halfway) = halfway {
                halfway.await;
                let Some(hovered) = target.upgrade() else {
                    return;
                };
                prepared = cx.update(|w, cx| hovered.tip(Opening::Delayed, w, cx)).ok();
            }
            reveal.await;
            if let Some(target) = target.upgrade() {
                let _ = cx.update(|w, cx| {
                    let tip = prepared.unwrap_or_else(|| target.tip(Opening::Delayed, w, cx));
                    target.session.borrow_mut().phase = Phase::Visible(tip);
                    w.refresh();
                });
            }
        });
        Phase::Waiting { _task: task }
    }

    fn tip(self: &Rc<Self>, opening: Opening, w: &mut Window, cx: &mut App) -> Tip {
        match &self.content {
            Content::Text { text, selector } => {
                let pointer = w.mouse_position();
                let target = Rc::downgrade(self);
                let view = cx.new(|_| HoverTooltip {
                    text: text.clone(),
                    selector: selector.clone(),
                    pointer,
                    opening,
                });
                Tip::Text(AnyTooltip {
                    view: view.into(),
                    mouse_position: pointer,
                    // Cached tab views can replay a request after its session was dismissed.
                    check_visible_and_update: Rc::new(move |_, _, _| {
                        target.upgrade().is_some_and(|t| {
                            let session = t.session.borrow();
                            session.active.ptr_eq(&target)
                                && matches!(session.phase, Phase::Visible(_))
                        })
                    }),
                })
            }
            Content::Blame(blame) => Tip::Blame(blame.open(opening, w, cx)),
        }
    }
}

impl Session {
    fn over_blame(&self, position: Point<Pixels>, margin: Pixels) -> bool {
        self.active.strong_count() > 0
            && matches!(&self.phase,
            Phase::Visible(Tip::Blame(popup)) if popup.contains(position, margin))
    }

    fn can_switch(&self, now: Instant) -> bool {
        match &self.phase {
            Phase::Visible(_) => self.active.strong_count() > 0,
            Phase::Grace(left) => now.duration_since(*left) < GRACE_PERIOD,
            Phase::Idle | Phase::Waiting { .. } => false,
        }
    }

    fn leave(&mut self, w: &mut Window, left: Option<Instant>) {
        self.phase = match (&self.phase, left) {
            (Phase::Visible(_), left) if self.active.strong_count() > 0 => {
                w.refresh();
                left.map_or(Phase::Idle, Phase::Grace)
            }
            (Phase::Grace(_), Some(_)) => return,
            _ => Phase::Idle,
        };
        self.active = Weak::new();
    }
}

// Paint before the controls to see the start of capture and the end of bubbling.
pub(super) fn layer(floating: bool, scope: Scope) -> impl IntoElement {
    canvas(
        move |_, w, _| {
            let state = window_session(w);
            {
                let mut session = state.borrow_mut();
                session.floating = floating;
                if session.scope != scope || session.window_active != w.is_window_active() {
                    session.scope = scope;
                    session.window_active = w.is_window_active();
                    session.leave(w, None);
                }
            }
            state
        },
        |_, state, w, _| {
            let moving = state.clone();
            w.on_mouse_event(move |event: &MouseMoveEvent, phase, w, cx| {
                let mut session = moving.borrow_mut();
                if phase.capture() {
                    // Bridge the gap between the attribution and its interactive card.
                    session.claimed =
                        session.over_blame(event.position, popup_ui::control_gap(w.rem_size()));
                } else if !session.claimed {
                    session.leave(w, Some(cx.background_executor().now()));
                }
            });
            dismiss_on(&state, w, |e: &MouseDownEvent| Some(e.position));
            dismiss_on(&state, w, |e: &ScrollWheelEvent| Some(e.position));
            dismiss_on(&state, w, |_: &MouseExitEvent| None);
        },
    )
    .absolute()
}

fn dismiss_on<E: MouseEvent>(
    session: &Rc<RefCell<Session>>,
    w: &mut Window,
    position: impl Fn(&E) -> Option<Point<Pixels>> + 'static,
) {
    let session = session.clone();
    w.on_mouse_event(move |event: &E, phase, w, _| {
        if phase.capture()
            && !position(event).is_some_and(|at| session.borrow().over_blame(at, px(0.)))
        {
            session.borrow_mut().leave(w, None);
        }
    });
}

enum Opening {
    Delayed,
    Instant,
}

struct HoverTooltip {
    text: SharedString,
    pointer: Point<Pixels>,
    selector: Option<String>,
    opening: Opening,
}

impl HoverTooltip {
    fn measure(&self, w: &Window, theme: &Theme) -> WrappedText {
        let rem = w.rem_size();
        let metrics = Typography::BodyMedium.at_rem(rem);
        let style = TextStyle {
            font_family: theme.font_family.clone(),
            color: theme.popover_foreground,
            font_weight: metrics.weight,
            ..w.text_style()
        };
        let max_width = dp(MAX_TEXT_WIDTH)
            .to_pixels(rem)
            .min(w.viewport_size().width - rem * 3.)
            .max(px(1.));
        let lines = w
            .text_system()
            .shape_text(
                self.text.clone(),
                metrics.size,
                &[style.to_run(self.text.len())],
                Some(max_width),
                None,
            )
            .unwrap_or_default();
        WrappedText::new(lines.into_vec(), metrics.line_height)
    }
}

impl Render for HoverTooltip {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let text = self.measure(w, theme);
        let border = border_width(w);
        let margin = dp(12.).to_pixels(w.rem_size());
        let padding = size(dp(8.), dp(2.)).map(|p| p.to_pixels(w.rem_size()));
        // GPUI chooses the side of the pointer using the final, unscaled size.
        let panel_size = text.size + padding.map(|p| (p + border) * 2.);
        let extent = panel_size.map(|length| length + margin * 2.);
        let pointer = self.pointer;
        let animate =
            matches!(self.opening, Opening::Delayed) && window_session(w).borrow().floating;
        let selector = self.selector.clone();
        let value = self.text.clone();
        let panel = div()
            .debug_selector(|| "Hover tooltip".into())
            .bg(theme.popover)
            .border_color(theme.border);
        canvas(
            move |bounds, w, cx| {
                let entrance = Entrance::for_opening("tooltip", animate, w, cx);
                let scale = entrance.scale;
                let rect = Bounds::new(bounds.origin + point(margin, margin), panel_size);
                let pivot = pointer.clamp(&rect.origin, &rect.bottom_right());
                let origin = rect.origin + (pivot - rect.origin) * (1. - scale);
                let width = text.size.width * scale;
                let label = text
                    .element(scale)
                    .w(width)
                    .debug_selector(|| selector.unwrap_or_else(|| format!("Tip {value}")));
                let panel = panel
                    .border(border * scale)
                    .px(padding.width * scale)
                    .py(padding.height * scale)
                    .child(label);
                let mut panel = entrance.fade(panel.rounded(px(6.) * scale).shadow_md());
                panel.prepaint_as_root(origin, panel_size.map(|v| v * scale).into(), w, cx);
                panel
            },
            |_, mut panel, w, cx| panel.paint(w, cx),
        )
        .w(extent.width)
        .h(extent.height)
    }
}

#[cfg(test)]
pub(crate) fn blame_footer_edge(cx: &mut VisualTestContext) -> crate::motion::ScrollEdge {
    let mut edge = None;
    cx.draw(
        Point::default(),
        Size::<AvailableSpace>::default(),
        |w, _| {
            if let Phase::Visible(Tip::Blame(popup)) = &window_session(w).borrow().phase {
                edge = Some(popup.footer_edge.clone());
            }
            div()
        },
    );
    edge.expect("visible blame tooltip")
}

#[cfg(test)]
mod tests {
    use super::{Scope, TooltipExt, layer, picker_tooltip};
    use gpui::{
        Context, MouseExitEvent, Pixels, ScrollWheelEvent, TestAppContext, VisualTestContext,
        Window, div, point, prelude::*, px, size,
    };
    use std::time::Duration;

    struct Toolbar;

    impl Render for Toolbar {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .child(layer(true, Scope::Workspace))
                .children(
                    ["Find", "Settings", "Refresh"]
                        .map(|name| div().id(name).size(px(40.)).hover_tooltip(name)),
                )
        }
    }

    fn move_to(cx: &mut VisualTestContext, x: f32) {
        cx.simulate_mouse_move(point(px(x), px(20.)), None, Default::default());
        cx.run_until_parked();
    }

    fn advance(cx: &mut VisualTestContext, ms: u64) {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn tooltip_switch_skips_the_rest_of_an_entrance_and_times_the_gap_from_exit(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|_, _| Toolbar);
        move_to(cx, 20.);
        advance(cx, 500);
        assert!(cx.debug_bounds("Tip Find").is_some());
        advance(cx, 35);
        move_to(cx, 60.);
        let instant = cx.debug_bounds("Tip Settings").unwrap();
        move_to(cx, 61.);
        advance(cx, 1000);
        assert_eq!(cx.debug_bounds("Tip Settings"), Some(instant));
        move_to(cx, 150.);
        advance(cx, 149);
        move_to(cx, 100.);
        let next = cx.debug_bounds("Tip Refresh").unwrap();
        advance(cx, 150);
        assert_eq!(cx.debug_bounds("Tip Refresh"), Some(next));
    }

    #[gpui::test]
    fn tooltip_wait_returns_after_150_ms_even_if_the_pointer_keeps_moving(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|_, _| Toolbar);
        move_to(cx, 20.);
        advance(cx, 500);
        move_to(cx, 150.);
        advance(cx, 100);
        move_to(cx, 160.);
        advance(cx, 50);
        move_to(cx, 60.);
        advance(cx, 499);
        assert!(cx.debug_bounds("Tip Settings").is_none());
        advance(cx, 1);
        let opening = cx.debug_bounds("Tip Settings").unwrap();
        advance(cx, 150);
        assert!(opening.size.width < cx.debug_bounds("Tip Settings").unwrap().size.width);
    }

    #[gpui::test]
    fn tooltip_wait_is_per_window_and_cancels_on_click_scroll_and_exit(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, first) = cx.add_window_view(|_, _| Toolbar);
        move_to(first, 20.);
        advance(first, 500);
        assert!(first.debug_bounds("Tip Find").is_some());
        move_to(first, 150.);
        let (_, second) = cx.add_window_view(|_, _| Toolbar);
        move_to(second, 20.);
        assert!(second.debug_bounds("Tip Find").is_none());
        second.simulate_click(point(px(20.), px(20.)), Default::default());
        advance(second, 500);
        assert!(second.debug_bounds("Tip Find").is_none());
        move_to(second, 60.);
        advance(second, 500);
        assert!(second.debug_bounds("Tip Settings").is_some());
        second.simulate_event(ScrollWheelEvent::default());
        move_to(second, 100.);
        advance(second, 499);
        second.simulate_event(MouseExitEvent::default());
        advance(second, 1);
        assert!(second.debug_bounds("Tip Refresh").is_none());
    }

    struct PickerRow(Pixels);

    impl Render for PickerRow {
        fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            w.set_rem_size(self.0);
            let label = format!("Review changes\n{}", "feature/".repeat(14));
            div()
                .size_full()
                .child(layer(true, Scope::Workspace))
                .child(picker_tooltip(
                    div().id("row").size_full(),
                    label,
                    "Full label".into(),
                ))
        }
    }

    #[gpui::test]
    fn tooltip_wraps_at_final_width_and_scales_from_the_pointer(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        for (rem, width) in [(12., 410.), (16., 1220.), (32., 410.), (32., 1800.)] {
            let rem = px(rem);
            let (_, cx) = cx.add_window_view(|_, _| PickerRow(rem));
            let viewport = size(px(width), px(720.));
            cx.simulate_resize(viewport);
            cx.run_until_parked();
            let pointer = point(viewport.width - px(2.), viewport.height - px(2.));
            cx.simulate_mouse_move(pointer, None, Default::default());
            cx.run_until_parked();
            let frames = [500, 75, 75].map(|ms| {
                advance(cx, ms);
                cx.debug_bounds("Full label").unwrap()
            });
            let settled = frames[2];
            let limit = (rem * 30.).min(viewport.width - rem * 3.);
            assert!(
                (settled.size.width - limit).abs() <= px(1.),
                "{settled:?} {limit:?}"
            );
            assert!(settled.size.height > rem * 3.);
            assert!(settled.left() >= px(0.) && settled.top() >= px(0.));
            assert!(settled.right() < pointer.x && settled.bottom() < pointer.y);
            for (frame, ms) in frames.into_iter().zip([0, 75, 150]) {
                let progress = crate::motion::entrance_progress(Duration::from_millis(ms));
                let scale = 0.97 + 0.03 * progress;
                assert!((frame.size.height - settled.size.height * scale).abs() <= px(1.));
                assert!((frame.size.width - settled.size.width * scale).abs() <= px(1.));
                assert!((frame.right() - settled.right()).abs() <= px(1.5));
                assert!((frame.bottom() - settled.bottom()).abs() <= px(1.5));
            }
        }
    }
}
