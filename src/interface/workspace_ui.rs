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

struct TransitionLayers {
    outgoing: Div,
    incoming: Div,
    fade: Div,
}

impl WorkspaceFrame {
    fn transition_layers(
        self,
        w: &Window,
        fade: Div,
        render: impl Fn(WorkspaceMode) -> Div,
    ) -> Option<TransitionLayers> {
        self.progress?;
        let layer = |mode| {
            let (x, opacity) = self.placement(mode);
            // Keep both edges on the same pixel grid throughout the slide.
            // Fractional shifts can otherwise change a wrapped field's width.
            let offset =
                (dp(x).to_pixels(w.rem_size()) * w.scale_factor()).round() / w.scale_factor();
            let surface = render(mode).absolute().top_0().left(offset);
            (surface.when(opacity == 0., |s| s.opacity(0.)), opacity)
        };
        let (outgoing, exit_opacity) = layer(self.active.other());
        let (incoming, enter_opacity) = layer(self.active);
        // GPUI applies parent opacity to every draw, which exposes rows under
        // sticky headers. Fade the one visible surface with a single fill.
        let fade = fade
            .absolute()
            .inset_0()
            .opacity(1. - exit_opacity.max(enter_opacity));
        Some(TransitionLayers {
            outgoing,
            incoming,
            fade,
        })
    }

    pub(super) fn layers(
        self,
        w: &Window,
        fade: Div,
        render: impl Fn(WorkspaceMode) -> Div,
    ) -> Div {
        let workspace = div().relative().flex().flex_1().w_full().min_h_0();
        let Some(layers) = self.transition_layers(w, fade, &render) else {
            return workspace.child(render(self.active));
        };

        // The window clips the horizontal slide. Leave the top edge open for
        // floating panel shadows, and shield the outgoing layer from input.
        workspace
            .child(layers.outgoing.id("outgoing-workspace"))
            .child(div().absolute().inset_0().occlude())
            .child(layers.incoming)
            .child(layers.fade)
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
        div()
            .flex()
            .size_full()
            .pr(layout.gutter_right + self.state.zoom.px(PANE_GAP))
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
    use super::Viewer;
    use gpui::{TestAppContext, VisualTestContext, div, prelude::*, rgb};
    use std::time::Duration;

    #[gpui::test]
    fn workspace_slide_only_fades_the_panel_fill(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        cx.update(gpui_component::init);
        let cx = cx.add_empty_window();
        let view = cx.update(|w, cx| cx.new(|cx| Viewer::new(data.path().into(), w, cx)));
        let switch = |cx: &mut VisualTestContext, files| {
            cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(files, w, cx)));
        };
        let sample = |cx: &mut VisualTestContext, panel| {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    let frame = v.workspace.frame(cx.background_executor().now());
                    let mut layers = frame.transition_layers(w, div().bg(rgb(panel)), |_| div())?;
                    assert_eq!(layers.fade.style().background, Some(rgb(panel).into()));
                    Some((
                        layers.outgoing.style().opacity.unwrap_or(1.),
                        layers.incoming.style().opacity.unwrap_or(1.),
                        layers.fade.style().opacity.unwrap(),
                    ))
                })
            })
        };
        for files in [true, false] {
            switch(cx, files);
            for (advance, outgoing, incoming, fade) in [
                (27, 1., 0., 0.0302 / 0.35),
                (198, 0., 1., (1. - 0.9506) / 0.65),
            ] {
                cx.executor().advance_clock(Duration::from_millis(advance));
                for panel in [0xffffff, 0x0d1117, 0x379e86] {
                    let (old, new, alpha) = sample(cx, panel).unwrap();
                    assert_eq!((old, new), (outgoing, incoming));
                    assert!((alpha - fade).abs() < 0.0001);
                }
                switch(cx, !files);
                let (old, new, alpha) = sample(cx, 0x379e86).unwrap();
                assert_eq!((old, new), (incoming, outgoing));
                assert!((alpha - fade).abs() < 0.0001);
                switch(cx, files);
            }
            cx.executor().advance_clock(crate::motion::PANEL_DURATION);
            assert!(sample(cx, 0x379e86).is_none());
        }
    }
}
