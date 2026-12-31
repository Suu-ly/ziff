use super::*;
use crate::selection::drag_scroll;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// Only the active document's laid-out text cells participate in drag hit testing.
#[derive(Default)]
pub(crate) struct CodeSurface {
    pub(super) cells: Rc<RefCell<Vec<CodeCell>>>,
    pub(crate) content_top: Option<Pixels>,
    covered: Vec<Bounds<Pixels>>,
}

impl CodeSurface {
    pub(super) fn clear(&mut self) {
        self.cells.borrow_mut().clear();
        self.covered.clear();
        self.content_top = None;
    }

    pub(crate) fn covered_at(&self, point: Point<Pixels>) -> bool {
        self.covered.iter().any(|area| area.contains(&point))
    }

    // Register behind the panel itself so its controls remain interactive.
    // Extend to nearby edges only, leaving exposed code and scrollbars usable.
    pub(crate) fn protect_panel(
        &mut self,
        panel: Bounds<Pixels>,
        frame: Bounds<Pixels>,
        w: &mut Window,
    ) {
        if panel.is_empty() {
            return;
        }
        let inset = dp(FLOATING_INSET).to_pixels(w.rem_size());
        let tolerance = px(1. / w.scale_factor());
        let extend = |edge: Pixels, limit: Pixels, gap: Pixels| {
            if (edge - limit).abs() <= tolerance {
                limit + gap
            } else {
                edge
            }
        };
        let protected = Bounds::from_corners(
            point(
                extend(panel.left(), frame.left(), -inset),
                extend(panel.top(), frame.top(), -inset),
            ),
            point(
                extend(panel.right(), frame.right(), inset),
                extend(panel.bottom(), frame.bottom(), inset),
            ),
        );
        w.insert_hitbox(protected, HitboxBehavior::BlockMouseExceptScroll);
        self.covered.push(protected);
    }

    pub(crate) fn len(&self) -> usize {
        self.cells.borrow().len()
    }

    pub(crate) fn truncate(&self, len: usize) {
        self.cells.borrow_mut().truncate(len);
    }
}

pub(super) struct CodeCell {
    pub file: usize,
    pub line: usize,
    pub represented_side: Option<Side>,
    pub split: bool,
    pub layout: TextLayout,
}

impl CodeCell {
    fn eligible_side(
        &self,
        gesture: SelectionDrag,
        current: Side,
        anchor: &crate::git::Line,
    ) -> Option<Side> {
        let side = self.represented_side.unwrap_or(current);
        // A unified context row may anchor a selection in either revision.
        (side == current
            || (!self.split
                && gesture.unit != SelectionUnit::Line
                && side.number(anchor).is_some()))
        .then_some(side)
    }
}

impl Viewer {
    pub(super) fn code_pointer_listener(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let document = self.document_target(self.mode());
        canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                // Window capture also sees presses inside occluding popups and on
                // controls that already hold keyboard focus.
                let pressed = view.clone();
                w.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                    if phase.capture() {
                        let _ = pressed.update(cx, |v, cx| v.set_focus_visible(false, cx));
                    }
                });
                let moving = view.clone();
                w.on_mouse_event(move |event: &MouseMoveEvent, phase, w, cx| {
                    let _ = moving.update(cx, |v, cx| {
                        // Observe moves even over occluding panels, after the word
                        // or hover card has had a chance to track this position.
                        if phase.bubble() {
                            v.pointer_left_code(event.position, cx);
                            return;
                        }
                        let Some(gesture) = v.selection_drag else {
                            return;
                        };
                        if !document.current(v)
                            || event.pressed_button != Some(MouseButton::Left)
                            || !v.focus.is_focused(w)
                            || v.resize_start.is_some()
                        {
                            v.selection_drag = None;
                            cx.notify();
                            return;
                        }
                        // Captured drags bypass the ordinary hitboxes.
                        if !v.code_surface.covered_at(event.position) {
                            v.drag_code(gesture, event.position, cx);
                        }
                    });
                });
                w.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && event.button == MouseButton::Left {
                        let _ = view.update(cx, |v, cx| {
                            if let Some(gesture) = v.selection_drag.take() {
                                // Resolve once on release. Empty clicks use the glyph
                                // under the pointer rather than the nearest caret.
                                if document.current(v)
                                    && gesture.unit != SelectionUnit::Line
                                    && v.selection.is_some_and(|(a, b)| a != b)
                                {
                                    v.highlight_selection(cx);
                                }
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn drag_code(
        &mut self,
        gesture: SelectionDrag,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let list = self.document_scroll();
        let mut viewport = list.viewport_bounds();
        if let Some(top) = self.code_surface.content_top {
            viewport = Bounds::from_corners(
                point(viewport.left(), top.max(viewport.top())),
                viewport.bottom_right(),
            );
        }
        if viewport.size.height <= px(0.) {
            return;
        }
        let next = self.selection_at_edge(gesture, pointer, viewport);
        if self.scroll_selection(gesture.start.file, pointer.y, viewport) {
            cx.notify();
        }
        if let Some(selection) = next
            && self.selection != Some(selection)
        {
            self.selection = Some(selection);
            cx.notify();
        }
    }

    fn selection_at_edge(
        &self,
        gesture: SelectionDrag,
        pointer: Point<Pixels>,
        viewport: Bounds<Pixels>,
    ) -> Option<(Pos, Pos)> {
        let start = gesture.start;
        let lines = &self.code_file(start.file)?.lines;
        let anchor = lines.get(start.line)?;
        let current = self.selection.map_or(start.side, |(a, _)| a.side);
        let y = pointer.y.clamp(viewport.top(), viewport.bottom());
        let cells = self.code_surface.cells.borrow();
        let (cell, side, hit_y) = cells
            .iter()
            .filter(|cell| cell.file == start.file)
            .filter_map(|cell| {
                let side = cell.eligible_side(gesture, current, anchor)?;
                let bounds = cell.layout.bounds();
                let top = bounds.top().max(viewport.top());
                let bottom = bounds.bottom().min(viewport.bottom());
                (bottom > top).then(|| {
                    (
                        cell,
                        side,
                        y.clamp(top, bottom - px(0.01).min(bottom - top)),
                    )
                })
            })
            .min_by_key(|(_, _, hit_y)| (*hit_y - y).abs())?;
        let hit = gesture
            .unit
            .hit(&cell.layout, point(pointer.x, hit_y), lines.get(cell.line)?);
        let pos = Pos {
            file: start.file,
            line: cell.line,
            side,
            byte: hit.start,
        };
        Some(gesture.selection_to(pos, hit.end))
    }

    // Don't scroll past the file that owns the selection into the next diff card.
    fn scroll_selection(&self, file: usize, y: Pixels, viewport: Bounds<Pixels>) -> bool {
        let cells = self.code_surface.cells.borrow();
        let line_height = cells.iter().find(|c| c.file == file).map_or_else(
            || code_line_height(self.state.zoom),
            |c| c.layout.line_height(),
        );
        let delta = drag_scroll(viewport, y, line_height);
        if delta == px(0.) {
            return false;
        }
        let list = self.document_scroll();
        if delta > px(0.) {
            let end = if self.files.enabled {
                list.item_count()
            } else {
                self.rows.partition_point(|r| r.file() <= file)
            };
            let distance = list
                .bounds_for_item(end.saturating_sub(1))
                .map_or(delta, |b| delta.min(b.bottom() - viewport.bottom()));
            if distance <= px(0.) {
                return false;
            }
            list.scroll_by(distance);
        } else {
            let first = if self.files.enabled {
                0
            } else {
                self.rows.partition_point(|r| r.file() < file)
            };
            let top = list.logical_scroll_top();
            if top.item_ix < first || (top.item_ix == first && top.offset_in_item <= px(0.)) {
                return false;
            }
            list.scroll_by(delta);
            // A single step can cross several short rows, including the file header.
            if list.logical_scroll_top().item_ix < first {
                list.scroll_to(ListOffset {
                    item_ix: first,
                    offset_in_item: px(0.),
                });
            }
        }
        true
    }
}

/// The press starts on a control, but movement and release can occur anywhere in
/// the window. Subscriptions live only as long as the field or popover.
pub(super) struct DragCapture {
    active: Rc<Cell<bool>>,
    _subscriptions: [Subscription; 2],
}

impl DragCapture {
    pub fn new<T: 'static>(focus: &FocusHandle, w: &mut Window, cx: &mut Context<T>) -> Self {
        let active = Rc::new(Cell::new(false));
        let blur = active.clone();
        let deactivate = active.clone();
        Self {
            active,
            _subscriptions: [
                cx.on_blur(focus, w, move |_, _, _| blur.set(false)),
                cx.observe_window_activation(w, move |_, w, _| {
                    if !w.is_window_active() {
                        deactivate.set(false);
                    }
                }),
            ],
        }
    }

    pub fn start(&self) {
        self.active.set(true);
    }

    pub fn listen(
        &self,
        w: &mut Window,
        on_drag: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) {
        let moving = self.active.clone();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase.capture() && moving.get() {
                if e.pressed_button == Some(MouseButton::Left) {
                    on_drag(e.position, w, cx);
                } else {
                    moving.set(false);
                }
            }
        });
        let release = self.active.clone();
        w.on_mouse_event(move |e: &MouseUpEvent, phase, _, _| {
            if phase.capture() && e.button == MouseButton::Left {
                release.set(false);
            }
        });
    }
}

/// Keep the component responsible for text layout, selection, IME and editing.
/// A GPUI viewport limits the auto-growing field to the visible rows and gives
/// the scrollbar, wheel and selection drag a single shared scroll position.
#[derive(IntoElement)]
pub(super) struct ScrollableInput {
    pub field: Entity<InputState>,
    pub frame: InputFrame,
    pub colors: Palette,
}

pub(super) enum InputFrame {
    Find {
        min_width: Rems,
        padding: Rems,
    },
    Note {
        available: Pixels,
        inline: bool,
        outgoing: bool,
        disabled: bool,
        scroll: ScrollHandle,
    },
}

struct InputViewport {
    scroll: ScrollHandle,
    capture: DragCapture,
    cursor: Option<usize>,
}

struct InputLayout {
    name: &'static str,
    track: TrackStyle,
    container: Div,
    input: AnyElement,
    line_height: Pixels,
    cap: Pixels,
}

fn note_input_inset() -> Pixels {
    gpui_component::Size::Medium.input_py() + px(1.)
}

pub(super) fn minimum_note_height(zoom: crate::zoom::Zoom) -> Pixels {
    // GPUI's input uses Window::line_height(), rounded to whole pixels.
    Typography::BodyMedium.resolve(zoom).line_height.round() + note_input_inset() * 2.
}

impl ScrollableInput {
    fn layout(&self, w: &Window, cx: &App) -> InputLayout {
        match self.frame {
            InputFrame::Find { min_width, padding } => {
                let line_height = Typography::BodySmall
                    .at_rem(w.rem_size())
                    .line_height
                    .round();
                InputLayout {
                    name: "Find text input",
                    track: TrackStyle::Flush,
                    container: div().min_w(min_width).flex_1().py(dp(2.)),
                    input: borderless_input(&self.field, cx)
                        .rounded(dp(14.))
                        .bg(transparent_black())
                        .px(padding)
                        .py_0()
                        .min_h(line_height)
                        .max_h_auto()
                        .into_any_element(),
                    line_height,
                    cap: line_height * 3.,
                }
            }
            InputFrame::Note {
                available,
                inline,
                outgoing,
                disabled,
                ..
            } => {
                let theme = Theme::global(cx);
                let inset = note_input_inset();
                let line_height = Typography::BodyMedium
                    .at_rem(w.rem_size())
                    .line_height
                    .round();
                let minimum = if inline { px(1.) } else { line_height };
                let cap = (available - inset * 2.).clamp(minimum, line_height * 6.);
                let focused = !disabled && self.field.read(cx).focus_handle(cx).is_focused(w);
                let radius = 12.;
                let frame = div()
                    .w_full()
                    .min_w_0()
                    .rounded(dp(radius))
                    .bg(if disabled {
                        theme.muted
                    } else if inline {
                        rgb(self.colors.surface(Surface::INPUT)).into()
                    } else {
                        theme.background
                    })
                    .py(inset - self.colors.border_width)
                    .border(self.colors.border_width)
                    .border_color(if inline {
                        rgb(self.colors.input_border(focused)).into()
                    } else if focused {
                        theme.ring
                    } else {
                        theme.input
                    })
                    .when(theme.shadow, |s| s.shadow_xs());
                InputLayout {
                    name: "Note text input",
                    track: TrackStyle::Rounded(radius),
                    container: frame,
                    input: if outgoing {
                        workspace_ui::outgoing_note(&self.field).into_any_element()
                    } else {
                        Input::new(&self.field)
                            .typography(Typography::BodyMedium)
                            .disabled(disabled)
                            .appearance(false)
                            .py_0()
                            .into_any_element()
                    },
                    line_height,
                    cap,
                }
            }
        }
    }
}

impl RenderOnce for ScrollableInput {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let InputLayout {
            name,
            track,
            container,
            input,
            line_height,
            cap,
        } = self.layout(w, cx);
        let field = self.field;
        let focus = field.read(cx).focus_handle(cx);
        let viewport = w.use_keyed_state(("input-viewport", field.entity_id()), cx, |w, cx| {
            InputViewport {
                scroll: match self.frame {
                    InputFrame::Find { .. } => ScrollHandle::new(),
                    InputFrame::Note { scroll, .. } => scroll,
                },
                capture: DragCapture::new(&focus, w, cx),
                cursor: None,
            }
        });
        let scroll = viewport.read(cx).scroll.clone();
        let down = viewport.clone();
        let wheel = viewport.clone();
        container
            .id(name)
            .debug_selector(move || name.into())
            .relative()
            .child(
                div()
                    .id(("input-scroll", field.entity_id()))
                    .debug_selector(move || format!("{name} viewport"))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .max_h(cap)
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        down.read(cx).capture.start();
                    })
                    .child(
                        div()
                            .debug_selector(move || format!("{name} content"))
                            .on_scroll_wheel(move |e, _, cx| {
                                let delta = e.delta.pixel_delta(line_height).y;
                                if scroll_by(&wheel.read(cx).scroll, -delta) {
                                    cx.notify(wheel.entity_id());
                                    cx.stop_propagation();
                                }
                            })
                            .child(input),
                    ),
            )
            .child(track.scrollbar("input-scrollbar", &scroll, self.colors))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, cx| {
                        viewport.update(cx, |s, cx| s.follow_cursor(&field, w, cx));
                        let view = w.current_view();
                        viewport.read(cx).capture.listen(w, move |position, _, cx| {
                            let delta = drag_scroll(scroll.bounds(), position.y, line_height);
                            if scroll_by(&scroll, delta) {
                                cx.notify(view);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

impl InputViewport {
    // Follow keyboard navigation and edits without fighting wheel or drag scrolling.
    fn follow_cursor(
        &mut self,
        field: &Entity<InputState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = field.read(cx).cursor();
        if self.cursor.replace(cursor) == Some(cursor)
            || self.capture.active.get()
            || !field.read(cx).focus_handle(cx).is_focused(w)
        {
            return;
        }
        let bounds = self.scroll.bounds();
        let caret = field.update(cx, |input, cx| {
            let range = input.selected_text_range(false, w, cx)?;
            let at = if range.reversed {
                range.range.start
            } else {
                range.range.end
            };
            input.bounds_for_range(at..at, bounds, w, cx)
        });
        if let Some(caret) = caret {
            let offset = self.scroll.offset().y;
            let delta = (caret.top() + offset - bounds.top()).min(px(0.))
                + (caret.bottom() + offset - bounds.bottom()).max(px(0.));
            if scroll_by(&self.scroll, delta) {
                let view = w.current_view();
                w.defer(cx, move |_, cx| cx.notify(view));
            }
        }
    }
}

pub(super) fn scroll_to_reveal(scroll: &ScrollHandle, bounds: Bounds<Pixels>) -> bool {
    let viewport = scroll.bounds();
    let delta = if bounds.top() < viewport.top() || bounds.size.height > viewport.size.height {
        bounds.top() - viewport.top()
    } else if bounds.bottom() > viewport.bottom() {
        bounds.bottom() - viewport.bottom()
    } else {
        return false;
    };
    scroll_by(scroll, delta)
}

pub(super) fn scroll_by(scroll: &ScrollHandle, delta: Pixels) -> bool {
    let offset = scroll.offset();
    let y = (offset.y - delta).clamp(-scroll.max_offset().height, px(0.));
    if y == offset.y {
        return false;
    }
    scroll.set_offset(point(offset.x, y));
    true
}

#[cfg(test)]
mod tests {
    use super::{InputFrame, InputState, Palette, ScrollableInput, THEMES};
    use gpui::{AppContext, Focusable, ScrollHandle, Styled, px, rgb};

    #[gpui::test]
    fn inline_note_field_keeps_its_focus_border(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        cx.add_empty_window().update(|w, cx| {
            let field = cx.new(|cx| InputState::new(w, cx));
            for focused in [false, true] {
                if focused {
                    w.focus(&field.read(cx).focus_handle(cx));
                }
                for name in THEMES {
                    let p = Palette::new(name, false);
                    let input = ScrollableInput {
                        field: field.clone(),
                        colors: p.for_dialog(),
                        frame: InputFrame::Note {
                            available: px(200.),
                            inline: true,
                            outgoing: false,
                            disabled: false,
                            scroll: ScrollHandle::new(),
                        },
                    };
                    let mut frame = input.layout(w, cx).container;
                    assert_eq!(frame.style().background, Some(rgb(p.layer).into()));
                    let border = if focused { p.accent } else { p.layer };
                    assert_eq!(frame.style().border_color, Some(rgb(border).into()));
                }
            }
        });
    }
}
