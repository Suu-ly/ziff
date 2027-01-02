use super::*;
use gpui_component::{Size, StyleSized};

// Mounting Input registers its focus handle even if the control is disabled.
pub(super) fn outgoing_filter(value: SharedString, hint: &'static str, p: Palette) -> Div {
    let text = if value.is_empty() {
        label(hint, p.dim)
    } else {
        label(value, p.text)
    };
    div()
        .overflow_hidden()
        .child(text.typography(Typography::BodySmall))
}

// Paint the same text inside the shared note viewport without registering
// a second focus target or any editor actions for the outgoing workspace.
pub(super) fn outgoing_note(note: &Entity<InputState>) -> Div {
    let size = Size::Medium;
    row()
        .w_full()
        .typography(Typography::BodyMedium)
        .input_px(size)
        .child(
            column()
                .size_full()
                .child(div().flex_1().child(note.clone())),
        )
}

impl WorkspaceFrame {
    pub(super) fn layers(self, w: &Window, render: impl Fn(WorkspaceMode) -> Div) -> Div {
        let workspace = div().relative().flex().flex_1().w_full().min_h_0();
        if self.progress.is_none() {
            return workspace.child(render(self.active));
        }
        let layer = |mode| {
            let (x, opacity) = self.placement(mode);
            // Snap translations to physical pixels to keep wrapped fields stable.
            let offset =
                (dp(x).to_pixels(w.rem_size()) * w.scale_factor()).round() / w.scale_factor();
            (render(mode).opacity(opacity), point(offset, px(0.)))
        };
        let (outgoing, exit_offset) = layer(self.active.other());
        let (incoming, enter_offset) = layer(self.active);
        let mut outgoing = outgoing.id("outgoing-workspace").into_any_element();
        let mut incoming = incoming.into_any_element();
        let slide = canvas(
            move |bounds, w, cx| {
                // Prepaint determines hit testing. Only the selected workspace
                // gets input, regardless of which surface is painted on top.
                let space = bounds.size.map(AvailableSpace::Definite);
                outgoing.prepaint_as_root(bounds.origin + exit_offset, space, w, cx);
                w.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
                incoming.prepaint_as_root(bounds.origin + enter_offset, space, w, cx);
                if self.foreground == self.active {
                    [outgoing, incoming]
                } else {
                    [incoming, outgoing]
                }
            },
            |_, layers, w, cx| {
                for mut layer in layers {
                    layer.paint(w, cx);
                }
            },
        );
        workspace
            .debug_selector(|| "Workspace slide".into())
            .child(slide.absolute().inset_0())
    }
}

pub(super) struct WorkspaceLayout {
    pub resize_width: Pixels,
    rail: Pixels,
    pub sidebar_width: Pixels,
    pub gutter_right: Pixels,
    document_inset: Pixels,
    minimum_document_width: Pixels,
}

impl WorkspaceLayout {
    pub fn new(view: &Viewer, width: Pixels, gutter_right: Pixels) -> Self {
        let zoom = view.state.zoom;
        let resize_width = view.sidebar_size(width);
        // Share the pane gap between the tree and handle without changing the saved width.
        let full_width = resize_width + zoom.px(PANE_GAP);
        let slide = view.sidebar_slide.value();
        Self {
            resize_width,
            rail: full_width - zoom.px(RESIZE_HANDLE),
            sidebar_width: full_width * slide,
            gutter_right,
            document_inset: zoom.px(PANE_GAP) * (1. - slide),
            minimum_document_width: view.minimum_document_width(width),
        }
    }

    pub fn document_left(&self) -> Pixels {
        self.sidebar_width + self.document_inset
    }
}

impl Viewer {
    pub(super) fn workspace_surface(
        &self,
        layout: &WorkspaceLayout,
        mode: WorkspaceMode,
        skeleton: Option<Hsla>,
        toasts: Option<&ToastLayout>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let skeleton = skeleton.filter(|_| {
            mode == WorkspaceMode::Diff
                || self.is_loading(LoadTrigger::Repository)
                || self.files.opening_repository()
        });
        let sidebar = (layout.sidebar_width > px(0.)).then(|| {
            row()
                .h_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .justify_end()
                .w(layout.sidebar_width)
                .when(mode == self.mode(), |s| s.track_focus(&self.sidebar_focus))
                .child(self.sidebar(mode, layout.rail, skeleton, w, cx))
                // Reserve the handle's space. The actual hit target stays fixed.
                .child(div().w(dp(RESIZE_HANDLE)).flex_shrink_0())
        });
        let document = match mode {
            WorkspaceMode::File if skeleton.is_none() => self.file_document(toasts, w, cx),
            _ => self.diff_document(skeleton, toasts, w, cx),
        };
        let gap = self.state.zoom.px(PANE_GAP);
        let right = layout.gutter_right + gap;
        div()
            .flex()
            .size_full()
            .pr(right)
            .when(self.workspace.is_fading(mode), |surface| {
                // Fill only the gutters. A full background would fade on top
                // of the destination a second time behind every opaque row.
                let rail_end =
                    (layout.sidebar_width - self.state.zoom.px(RESIZE_HANDLE)).max(px(0.));
                surface.child(
                    div()
                        .absolute()
                        .inset_0()
                        .left(rail_end)
                        .border_l(layout.document_left() - rail_end)
                        .border_r(right)
                        .border_b(gap)
                        .border_color(rgb(self.colors.panel)),
                )
            })
            .children(sidebar)
            .child(
                // Only the document overflows. Keep the viewport and its gutter
                // inside the window so the toolbar and scrollbars stay usable.
                column()
                    .debug_selector(|| "Document viewport".into())
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .pl(layout.document_inset)
                    .when(skeleton.is_none(), |s| s.pb(dp(PANE_GAP)))
                    .child(document.min_w(layout.minimum_document_width)),
            )
    }
}

// Reuse the last layout of the outgoing list. Only paint the measured rows
// already on screen, without moving the saved scroll handle or attaching a list.
pub(super) fn outgoing_rows(scroll: &ListState, render: impl Fn(usize) -> Div) -> Div {
    let viewport = scroll.viewport_bounds();
    let visible = scroll.logical_scroll_top().item_ix..scroll.item_count();
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .children(visible.map_while(|ix| {
            let bounds = scroll.bounds_for_item(ix)?;
            (bounds.top() < viewport.bottom()).then(|| {
                render(ix)
                    .id(("outgoing-row", ix))
                    .absolute()
                    .top(bounds.top() - viewport.top())
                    .w(viewport.size.width)
                    .h(bounds.size.height)
            })
        }))
}

#[cfg(test)]
mod tests {
    use super::{WorkspaceFrame, WorkspaceMode::*};
    use gpui::{AvailableSpace, Point, TestAppContext, canvas, div, prelude::*, px, size};
    use std::{cell::RefCell, rc::Rc};

    #[gpui::test]
    fn workspace_slide_separates_paint_order_from_input_order(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let space = size(px(640.), px(480.)).map(AvailableSpace::Definite);
        for foreground in [Diff, File] {
            for active in [foreground.other(), foreground] {
                let frame = WorkspaceFrame {
                    foreground,
                    active,
                    progress: Some(0.35),
                };
                let prepainted = Rc::new(RefCell::new(Vec::new()));
                let painted = Rc::new(RefCell::new(Vec::new()));
                cx.draw(Point::default(), space, |w, _| {
                    frame
                        .layers(w, |mode| {
                            let inputs = prepainted.clone();
                            let draws = painted.clone();
                            div().size_full().child(canvas(
                                move |_, _, _| inputs.borrow_mut().push(mode),
                                move |_, _, _, _| draws.borrow_mut().push(mode),
                            ))
                        })
                        .size_full()
                });
                assert_eq!(*prepainted.borrow(), [active.other(), active]);
                assert_eq!(*painted.borrow(), [foreground.other(), foreground]);
            }
        }
    }
}
