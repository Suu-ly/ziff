use super::*;
use crate::snapshot::Document;

impl Viewer {
    pub(crate) fn source_row(&self, line: usize, cx: &Context<Self>) -> Div {
        self.cell(0, (None, Some(line)), Side::Source, false, cx)
    }
    pub(super) fn file_document(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        column()
            .id("source-pane")
            .debug_selector(|| "File pane".into())
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded(dp(CARD_RADIUS))
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(self.file_contents(cx))
            .when(
                self.blame.is_some() || self.review.source_worktree.is_some(),
                |pane| pane.child(self.file_attribution(w, cx)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| crate::cards::mask_corners(bounds, p.panel, w),
                )
                .absolute()
                .inset_0(),
            )
    }

    fn file_attribution(&self, w: &Window, cx: &Context<Self>) -> Div {
        let attribution = self
            .review_metadata(w)
            .id("file-attribution")
            .debug_selector(|| "File attribution".into())
            .rounded_full()
            .bg(rgb(self.colors.layer))
            .px_3()
            .py_1()
            .occlude()
            .on_scroll_wheel(cx.listener(|v, e: &ScrollWheelEvent, _, cx| {
                if let Some(tab) = v.files.tab() {
                    tab.scroll.scroll_by(-e.delta.pixel_delta(px(20.)).y);
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        row()
            .absolute()
            .left(dp(FLOATING_INSET))
            .right(dp(FLOATING_INSET))
            .bottom(dp(FLOATING_INSET))
            .justify_end()
            .child(attribution)
    }

    fn file_contents(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let pane = column().size_full().min_w_0().min_h_0();
        let message = |text: String| {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(label(text, p.dim))
        };
        if let Some(error) = &self.files.error {
            return pane.child(message(error.clone()));
        }
        let Some(tab) = self.files.tab() else {
            return pane.child(review_state_message(ReviewState::NoFiles, p.dark));
        };
        let pane = pane.child(
            row()
                .w_full()
                .h(dp(HEADER_HEIGHT))
                .flex_shrink_0()
                .pl_3()
                .pr(dp(DIFF_BAND_PADDING))
                .py(dp(DIFF_BAND_PADDING))
                .gap_2()
                .bg(rgb(p.layer))
                .child(
                    label(tab.path.display().to_string(), p.text)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .when(
                    matches!(tab.document, Some(Document::Text(..) | Document::Binary)),
                    |header| {
                        header.child(
                            self.editor_button("open-source", cx, |v, cx| {
                                if let Some(target) = v.active_tab_editor_target() {
                                    v.open_target(target, cx);
                                }
                            })
                            .debug_selector(|| "Open source file".into()),
                        )
                    },
                ),
        );
        match &tab.document {
            Some(Document::Text(..)) => {
                let view = cx.entity();
                pane.child(
                    column()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            list(
                                tab.scroll.clone(),
                                cx.processor(|v, line, _, cx| {
                                    v.source_row(line, cx).into_any_element()
                                }),
                            )
                            .size_full(),
                        )
                        .child(
                            canvas(
                                move |bounds, w, cx| {
                                    view.update(cx, |v, cx| {
                                        v.center_search_result(bounds, None, w, cx)
                                    })
                                },
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
            }
            Some(Document::Binary) => pane.child(message("Binary file".into())),
            Some(Document::Message(text)) => pane.child(message(text.clone())),
            None => pane.child(div().p_3().child(spinner(p.dim, 16))),
        }
    }
}
