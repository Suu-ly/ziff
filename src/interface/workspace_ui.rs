use super::*;
use gpui_component::{Size, StyleSized};

// Mounting Input registers its focus handle even if the control is disabled.
pub(super) fn outgoing_filter(value: SharedString, hint: &'static str, p: Palette) -> Div {
    let text = if value.is_empty() {
        label(hint, p.dim)
    } else {
        label(value, p.text)
    };
    div().overflow_hidden().child(text.text_size(dp(13.)))
}

// InputState paints the same multiline text, placeholder and scroll offset as
// Input. Only the outer Input would bind focus, actions and mouse handlers.
pub(super) fn outgoing_note(note: &Entity<InputState>, cap: Pixels, p: Palette) -> Div {
    let size = Size::Medium;
    row()
        .w_full()
        .max_h(cap)
        .line_height(rems(1.25))
        .input_text_size(size)
        .input_px(size)
        .input_py(size)
        .border_1()
        .border_color(rgb(p.border))
        .rounded(dp(12.))
        .bg(rgb(p.panel))
        .child(
            column()
                .size_full()
                .child(div().flex_1().child(note.clone())),
        )
}

impl WorkspaceFrame {
    pub(super) fn layers(self, w: &Window, render: impl Fn(WorkspaceMode) -> Div) -> Div {
        let workspace = div()
            .relative()
            .flex()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden();
        if self.progress.is_none() {
            return workspace.child(render(self.active));
        }

        let layer = |mode| {
            let (x, opacity) = self.placement(mode);
            // Keep both edges on the same pixel grid throughout the slide.
            // Fractional shifts can otherwise change a wrapped field's width.
            let offset =
                (dp(x).to_pixels(w.rem_size()) * w.scale_factor()).round() / w.scale_factor();
            render(mode)
                .absolute()
                .top_0()
                .left(offset)
                .opacity(opacity)
        };
        // One mask and one event shield cover the whole workspace, including
        // the strips exposed as the two surfaces pass under the divider.
        workspace
            .child(layer(self.active.other()).id("outgoing-workspace"))
            .child(div().absolute().inset_0().occlude())
            .child(layer(self.active))
    }
}

pub(super) struct WorkspaceLayout {
    pub rail: Pixels,
    pub sidebar_width: Pixels,
    pub gutter_right: Pixels,
    overlay_tree: bool,
    document_inset: Pixels,
}

impl WorkspaceLayout {
    pub fn new(view: &Viewer, width: Pixels, gutter_right: Pixels) -> Self {
        let zoom = view.state.zoom;
        let rail = view.sidebar_size(width);
        let slide = view.sidebar_slide.value();
        let overlay_tree = width < zoom.px(660.);
        Self {
            rail,
            sidebar_width: (rail + zoom.px(RESIZE_HANDLE)) * slide,
            gutter_right,
            overlay_tree,
            document_inset: zoom.px(PANE_GAP) * if overlay_tree { 1. } else { 1. - slide },
        }
    }

    pub fn document_left(&self) -> Pixels {
        if self.overlay_tree {
            self.document_inset
        } else {
            self.sidebar_width + self.document_inset
        }
    }
}

impl Viewer {
    pub(super) fn workspace_surface(
        &self,
        layout: &WorkspaceLayout,
        mode: WorkspaceMode,
        skeleton: Option<Hsla>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let mut sidebar = (layout.sidebar_width > px(0.)).then(|| {
            row()
                .when(layout.overlay_tree, |s| {
                    s.absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .occlude()
                        .bg(rgb(self.colors.panel))
                        .shadow_md()
                })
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
            WorkspaceMode::File => self.file_document(w, cx),
            WorkspaceMode::Diff => self.diff_document(skeleton, w, cx),
        };
        div()
            .flex()
            .size_full()
            .pr(layout.gutter_right + self.state.zoom.px(PANE_GAP))
            .children(sidebar.take_if(|_| !layout.overlay_tree))
            .child(
                column()
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .pl(layout.document_inset)
                    .when(skeleton.is_none(), |s| s.pb(dp(PANE_GAP)))
                    .child(document),
            )
            .children(sidebar)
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
