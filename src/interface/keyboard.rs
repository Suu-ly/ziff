use super::*;

/// GPUI clicks the focused button on key-up. A popup can handle the press
/// on key-down and return focus to its trigger before the release arrives.
#[derive(Default)]
pub(crate) struct PopupKeys {
    enter: bool,
    space: bool,
}

impl PopupKeys {
    fn activation(&mut self, key: &str) -> Option<&mut bool> {
        match key {
            "enter" => Some(&mut self.enter),
            "space" => Some(&mut self.space),
            _ => None,
        }
    }

    pub(super) fn consume(&mut self, stroke: &Keystroke) {
        if let Some(handled) = self.activation(&stroke.key) {
            *handled = true;
        }
    }

    pub(crate) fn take(&mut self, stroke: &Keystroke) -> bool {
        self.activation(&stroke.key).is_some_and(std::mem::take)
    }
}

/// A group has one Tab stop. While browsing, move that stop with focus so
/// Tab and Shift+Tab both leave the group even before a choice is confirmed.
pub(crate) struct ChoiceFocus {
    pub(crate) handles: Vec<FocusHandle>,
    axis: Axis,
}

impl ChoiceFocus {
    pub(crate) fn new(handles: Vec<FocusHandle>, axis: Axis) -> Self {
        Self { handles, axis }
    }

    pub(crate) fn vertical(count: usize, cx: &App) -> Self {
        Self::new(
            (0..count).map(|_| cx.focus_handle()).collect(),
            Axis::Vertical,
        )
    }

    pub(super) fn bind<'a>(
        &'a self,
        w: &Window,
        scroll: &'a ScrollHandle,
    ) -> impl Fn(Stateful<Div>, usize, bool) -> Stateful<Div> + 'a {
        let focused = self.handles.iter().position(|h| h.is_focused(w));
        move |row, i, selected| {
            let stop = focused.map_or(selected, |current| current == i);
            let handle = self.handles[i].clone().tab_stop(stop);
            let previous = i.checked_sub(1).map(|i| self.handles[i].clone());
            let next = self.handles.get(i + 1).cloned();
            let axis = self.axis;
            row.track_focus(&handle)
                .child(reveal_focus(&handle, scroll))
                .on_key_down(move |e, w, cx| {
                    if e.keystroke.modifiers != Modifiers::default() {
                        return;
                    }
                    let target = match (axis, e.keystroke.key.as_str()) {
                        (Axis::Vertical, "up") | (Axis::Horizontal, "left") => &previous,
                        (Axis::Vertical, "down") | (Axis::Horizontal, "right") => &next,
                        _ => return,
                    };
                    if let Some(target) = target {
                        w.focus(target);
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                })
        }
    }
}

// Nested controls are not direct children of their ScrollHandle. Measure
// their actual bounds once on focus entry, leaving manual scrolling alone.
pub(super) fn reveal_focus(
    handle: &FocusHandle,
    scroll: &ScrollHandle,
) -> impl IntoElement + use<> {
    focus_marker(handle, Some(scroll.clone()))
}

fn focus_marker(handle: &FocusHandle, scroll: Option<ScrollHandle>) -> impl IntoElement + use<> {
    let focus = handle.clone();
    canvas(
        move |bounds, w, cx| {
            let focused = focus.is_focused(w);
            let entered = w.with_global_id("focus-reveal".into(), |id, w| {
                w.with_element_state(id, |last: Option<bool>, _| {
                    (focused && last != Some(true), focused)
                })
            });
            if !entered {
                return;
            }
            // The absolutely positioned canvas sits inside the control's focus border.
            let bounds = bounds.dilate(px(2.));
            let Some(scroll) = &scroll else {
                // Virtualized GPUI lists handle the reveal during their prepaint pass.
                w.request_autoscroll(bounds);
                return;
            };
            if selection_scroll::scroll_to_reveal(scroll, bounds) {
                w.defer(cx, |w, _| w.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

// Give ordinary buttons the same stable focus identity as explicitly
// tracked controls, scoped to the lifetime of their element.
#[derive(IntoElement)]
pub(crate) struct ScrollButton {
    button: Stateful<Div>,
    scroll: Option<ScrollHandle>,
}

pub(crate) fn scroll_button(button: Stateful<Div>, scroll: &ScrollHandle) -> ScrollButton {
    ScrollButton {
        button,
        scroll: Some(scroll.clone()),
    }
}

pub(super) fn list_button(button: Stateful<Div>, active: bool) -> AnyElement {
    if active {
        ScrollButton {
            button,
            scroll: None,
        }
        .into_any_element()
    } else {
        button.tab_stop(false).into_any_element()
    }
}

impl RenderOnce for ScrollButton {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.button).expect("stateful button");
        let focus = w.with_global_id(id, |id, w| {
            w.with_element_state(id, |last: Option<FocusHandle>, _| {
                let handle = last.unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                (handle.clone(), handle)
            })
        });
        self.button
            .track_focus(&focus)
            .child(focus_marker(&focus, self.scroll))
    }
}
