use super::*;
use crate::image_preview::{Location, Pair};
use crate::snapshot::Document;

fn file_loader(color: u32) -> Div {
    div().flex().items_center().justify_center().child(
        div()
            .id("file-loader")
            .size(dp(16.))
            .debug_selector(|| "File spinner".into())
            .child(spinner(color, 16)),
    )
}

impl Viewer {
    pub(crate) fn source_row(&self, line: usize, cx: &Context<Self>) -> Div {
        self.cell(
            WorkspaceMode::File,
            0,
            (None, Some(line)),
            Side::Source,
            false,
            cx,
        )
    }
    pub(super) fn file_document(
        &self,
        toasts: Option<&ToastLayout>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors;
        #[cfg(test)]
        let record = (self.files.enabled && self.file_frames.is_some()).then(|| cx.entity());
        let blame = self.attribution(WorkspaceMode::File);
        column()
            .id(("source-pane", self.files.generation))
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
                self.files.tab().and_then(|t| t.preview()).is_none()
                    && (blame.is_some() || self.review.source_worktree.is_some()),
                |pane| pane.child(self.document_attribution(WorkspaceMode::File, toasts, w, cx)),
            )
            .child(
                canvas(
                    move |_, _, _cx| {
                        #[cfg(test)]
                        if let Some(view) = record {
                            view.update(_cx, |v, _| {
                                let top = v.files.text().map(|_| {
                                    (
                                        v.files.tab().unwrap().id,
                                        v.document_scroll().logical_scroll_top(),
                                    )
                                });
                                if let Some(frames) = &mut v.file_frames {
                                    frames.push(top)
                                }
                            });
                        }
                    },
                    move |bounds, _, w, _| crate::cards::mask_corners(bounds, p.panel, w),
                )
                .absolute()
                .inset_0(),
            )
    }

    fn attribution_pill(&self, content: Div) -> Div {
        content
            .rounded_full()
            .bg(rgb(self.colors.surface(Surface::ATTRIBUTION_BADGE)))
            .px_3()
            .py_1()
            .occlude()
    }

    pub(super) fn document_attribution(
        &self,
        mode: WorkspaceMode,
        toasts: Option<&ToastLayout>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let document = self.document_target(mode);
        let files = mode == WorkspaceMode::File;
        let attribution = self
            .attribution_pill(self.review_metadata(mode, w))
            .debug_selector(move || {
                if files {
                    "File attribution".into()
                } else {
                    "Diff attribution".into()
                }
            })
            .id(if files {
                "file-attribution"
            } else {
                "diff-attribution"
            })
            .on_scroll_wheel(cx.listener(move |v, e: &ScrollWheelEvent, w, cx| {
                if !files && document.current(v) {
                    v.scroll_diff_overlay(e, w, cx);
                } else if document.current(v)
                    && let Some(tab) = v.files.tab()
                {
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
            .when_some(toasts, |s, layout| layout.avoid_children(s))
            .child(attribution)
    }

    fn file_contents(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let pane = column().size_full().min_w_0().min_h_0();
        let message = |content: Div| {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(content)
        };
        if let Some(error) = &self.files.error {
            return pane.child(message(error_message(error.clone(), p)));
        }
        let Some(tab) = self.files.tab() else {
            return pane.child(review_state_message(ReviewState::NoFiles, p));
        };
        let location = Location::Tab(tab.id);
        let document = self.document_target(WorkspaceMode::File);
        let path = row()
            .id("file-header-path")
            .cursor_pointer()
            .h_full()
            .flex_1()
            .min_w_0()
            .pl_3()
            .child(
                label(tab.path.display().to_string(), p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            );
        let pane = pane.child(
            row()
                .id(("file-header", tab.id.0))
                .debug_selector(|| "File header".into())
                .capture_any_mouse_down(Self::file_header_secondary_click(document, cx))
                .w_full()
                .h(dp(HEADER_HEIGHT))
                .flex_shrink_0()
                .pr(dp(DIFF_BAND_PADDING))
                .gap_2()
                .bg(rgb(p.surface(Surface::Header)))
                .child(self.header_control(location, path, cx, |v, _, cx| {
                    if let Some(tab) = v.files.tab() {
                        v.copy_file_path(tab.path.clone(), cx);
                    }
                }))
                .when_some(
                    tab.image.filter(|b| !self.previews.failed(*b)),
                    |header, blob| {
                        if blob.svg() {
                            header.child(
                                self.file_svg_toggle(tab.id, tab.show_text, cx)
                                    .tab_stop(self.files.enabled),
                            )
                        } else {
                            self.playback_button(header, location, Pair::single(blob), cx)
                        }
                    },
                )
                .when(tab.can_open_in_editor(), |header| {
                    header.child(
                        self.editor_button("open-source", location, cx, move |v, cx| {
                            if let Some(target) = v.active_tab_editor_target() {
                                v.open_target(target, cx);
                            }
                        })
                        .tab_stop(self.files.enabled)
                        .debug_selector(|| "Open source file".into()),
                    )
                }),
        );
        if let Some(blob) = tab.preview() {
            return pane.child(
                column()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .child(
                        self.image_canvas(location, Pair::single(blob), blob, cx)
                            .size_full()
                            .debug_selector(|| "File image".into()),
                    )
                    .when(self.previews.loading(blob), |content| {
                        content.child(file_loader(p.dim).absolute().inset_0())
                    }),
            );
        }
        match &tab.document {
            Some(Document::Text(file, _)) => {
                if !self.files.enabled {
                    return pane.child(div().relative().flex_1().min_h_0().child(
                        workspace_ui::outgoing_rows(&tab.scroll, |ix| self.source_row(ix, cx)),
                    ));
                }
                let view = cx.entity();
                let preparing_source = self
                    .center_match
                    .as_ref()
                    .is_some_and(|g| g.source_range.is_some());
                pane.child(
                    column()
                        .id(("source-rows", self.document_layout))
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .on_any_mouse_down(
                            DiffLocation {
                                document,
                                file: 0,
                                side: Side::Source,
                                cells: (None, file.lines.len().checked_sub(1)),
                            }
                            .secondary_click(cx),
                        )
                        // The list reads its initial offset in prepaint. Measure the destination
                        // against the final pane width before the list lays out its first rows.
                        .when(preparing_source, |pane| {
                            let view = view.clone();
                            pane.child(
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
                            )
                        })
                        .child(
                            list(
                                tab.scroll.clone(),
                                cx.processor(|v, line, w, cx| {
                                    v.request_file_page(line, w, cx);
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
                        )
                        .child(scrollbar::document(
                            ("source-bar", tab.id.0),
                            &tab.scroll,
                            p,
                        )),
                )
            }
            Some(Document::Binary) => pane.child(message(label("Binary file", p.dim))),
            Some(Document::Message(text)) => pane.child(message(label(text.clone(), p.dim))),
            Some(Document::Error(text)) => pane.child(message(error_message(text.clone(), p))),
            None => pane.child(file_loader(p.dim).w_full().min_h_0().flex_1()),
        }
    }
}
