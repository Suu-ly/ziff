use super::*;
use crate::snapshot::Document;

impl Viewer {
    pub(super) fn tab_strip(&self, w: &Window, cx: &Context<Self>) -> Div {
        let handle = &self.files.tab_strip;
        if self.files.reveal_tab.take()
            && let Some(active) = self.files.active
        {
            handle.scroll_to_item(active);
        }
        let edges = self.files.tab_edges.clone();
        let scroll = handle.clone();
        let color = self.colors.border;
        let last = self.files.tabs.len().checked_sub(1);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(
                row()
                    .id("file-tabs")
                    .track_scroll(handle)
                    .w_full()
                    .overflow_x_scroll()
                    .gap_1()
                    .debug_selector(|| "File tabs".into())
                    .children(
                        self.files
                            .tabs
                            .iter()
                            .enumerate()
                            .map(|(i, _)| self.file_tab(i, w, cx)),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let viewport = scroll.bounds();
                        let offset = scroll.offset().x;
                        let tolerance = px(1. / w.scale_factor());
                        let clipped = [
                            scroll
                                .bounds_for_item(0)
                                .is_some_and(|b| b.left() + offset < viewport.left() - tolerance),
                            last.and_then(|i| scroll.bounds_for_item(i))
                                .is_some_and(|b| b.right() + offset > viewport.right() + tolerance),
                        ];
                        for (index, clipped) in clipped.into_iter().enumerate() {
                            let opacity = edges[index].opacity(clipped, std::time::Instant::now());
                            if (clipped && opacity < 1.) || (!clipped && opacity > 0.) {
                                w.request_animation_frame();
                            }
                            let width = w.rem_size() / 16.;
                            let x = if index == 0 {
                                bounds.left()
                            } else {
                                bounds.right() - width
                            };
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x, bounds.top()),
                                    size(width, bounds.size.height),
                                ),
                                Hsla::from(rgb(color)).opacity(opacity * 0.75),
                            ));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    fn file_tab(&self, i: usize, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let tab = &self.files.tabs[i];
        let path = tab.path.clone();
        let hint = path.display().to_string();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let p = self.colors;
        let focused = tab.focus.contains_focused(w, cx);
        let active = self.files.active == Some(i);
        let group: SharedString = format!("tab-{i}").into();
        let close = control(("close-tab", i), false, p)
            .size(dp(18.))
            .when(!active && !focused, |s| s.invisible())
            .group_hover(group.clone(), |s| s.visible())
            .debug_selector(|| format!("close-{}", path.display()))
            .child(
                Symbol::Close
                    .icon_at(p.text, 10)
                    .debug_selector(|| format!("tab-close-glyph-{}", path.display())),
            )
            .tooltip(|w, cx| gpui_component::tooltip::Tooltip::new("Close tab").build(w, cx))
            .on_click(cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                v.close_file_tab(i, w, cx);
            }));
        row()
            .id(("source-tab", i))
            .group(group)
            .track_focus(&tab.focus)
            .debug_selector(|| format!("tab-{}", path.display()))
            .h(dp(TAB_HEIGHT))
            .px_2()
            .gap_1()
            .rounded_full()
            .flex_shrink_0()
            .when(active, |s| s.bg(rgb(p.layer)))
            .cursor_pointer()
            .child(
                crate::file_icons::image(crate::file_icons::filename_icon(&name, p.dark), 12.)
                    .debug_selector(|| format!("tab-icon-{}", path.display())),
            )
            .child(
                label(name.to_string(), p.text)
                    .debug_selector(|| format!("tab-label-{}", path.display()))
                    .ml_1()
                    .line_height(dp(16.))
                    .whitespace_nowrap()
                    .text_size(dp(12.)),
            )
            .child(close)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |v, _, w, cx| {
                v.open_snapshot_file(&path, false, cx);
                w.focus(&v.files.tabs[i].focus);
            }))
    }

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
