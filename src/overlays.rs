use crate::{
    cards::{CardFrame, mask_corners},
    viewer::{DiffReveal, FLOATING_INSET, Row, Viewer, WorkspaceMode},
};
use gpui::{prelude::*, *};

impl Viewer {
    // While the incoming tree is visible, keep just the composer over the
    // loading placeholder, anchored to the last measured diff rows.
    pub(crate) fn refresh_draft_overlay(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        canvas(
            move |viewport, w, cx| prepaint_draft(&view, viewport, w, cx),
            |_, draft, w, cx| {
                if let Some((mut editor, _)) = draft {
                    editor.paint(w, cx);
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub(crate) fn with_diff_overlays(&self, rows: Div, cx: &Context<Self>) -> Div {
        // GPUI fades individual draws. When Diff is on top, paint the list
        // through a mask so rows cannot show through the fading pinned header.
        if self.workspace.is_fading(WorkspaceMode::Diff) {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(self.diff_overlays(Some(rows.size_full().into_any_element()), cx))
        } else {
            rows.child(self.diff_overlays(None, cx))
        }
    }

    // Position overlays after list prepaint, when wrapped text, the actual
    // scroll offset and both file headers have final bounds.
    fn diff_overlays(&self, mut rows: Option<AnyElement>, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let active = !self.files.enabled;
        canvas(
            move |viewport, w, cx| {
                if let Some(rows) = &mut rows {
                    rows.prepaint_as_root(
                        viewport.origin,
                        viewport.size.map(AvailableSpace::Definite),
                        w,
                        cx,
                    );
                }
                let (sticky, endpoint, scroll, reveal, mut cards, backdrop) =
                    view.update(cx, |v, cx| {
                        let cards = v.visible_cards(viewport);
                        let sticky = cards.first().and_then(|card| v.pinned_header(card, w, cx));
                        if !active {
                            return (sticky, None, v.scroll.clone(), None, cards, v.colors.panel);
                        }
                        #[cfg(test)]
                        if let Some(frames) = &mut v.tree_frames {
                            frames.push((v.active_file, v.sidebar_scroll.offset().y));
                        }
                        v.observe_blame_files(&cards, cx);
                        v.observe_visible_source(&cards, viewport, cx);
                        v.observe_diff_scripts(&cards, cx);
                        let endpoint = v.selection_point.take().filter(|_| {
                            v.can_edit_notes()
                                && v.inline_draft.is_none()
                                && v.picker.is_none()
                                && v.diff_menu.is_none()
                                && v.selection_drag.is_none()
                                && v.selection.is_some_and(|(a, b)| a != b)
                        });
                        (
                            sticky,
                            endpoint,
                            v.scroll.clone(),
                            v.pending_reveal.take(),
                            cards,
                            v.colors.panel,
                        )
                    });
                let mut pinned = None;
                let mut floating = None;
                let mut content_top = viewport.top();
                if let (Some(mut header), Some(frame)) = (sticky, cards.first_mut()) {
                    let available = size(
                        AvailableSpace::Definite(viewport.size.width),
                        AvailableSpace::MinContent,
                    );
                    let height = header.layout_as_root(available, w, cx).height;
                    let y = frame.pin_header(viewport.top(), height);
                    header.prepaint_at(point(viewport.left(), y), w, cx);
                    pinned = Some(header);
                    content_top = y + height;
                }
                if let Some(DiffReveal::Visible(ix)) = reveal {
                    if let Some(bounds) = scroll.bounds_for_item(ix) {
                        let delta = if bounds.top() < content_top
                            || bounds.size.height > viewport.bottom() - content_top
                        {
                            bounds.top() - content_top
                        } else {
                            (bounds.bottom() - viewport.bottom()).max(px(0.))
                        };
                        if delta != px(0.) {
                            scroll.scroll_by(delta);
                            w.request_animation_frame();
                        }
                    } else {
                        // A new composer may be outside the measured rows after rebuilding.
                        scroll.scroll_to(ListOffset {
                            item_ix: ix,
                            offset_in_item: px(0.),
                        });
                        view.update(cx, |v, cx| {
                            v.pending_reveal = Some(DiffReveal::Visible(ix));
                            cx.notify();
                        });
                        w.request_animation_frame();
                    }
                }
                if let Some(at) = endpoint.filter(|p| viewport.contains(p) && p.y >= content_top) {
                    let bounds = Bounds::from_corners(
                        point(viewport.left(), content_top),
                        viewport.bottom_right(),
                    );
                    let button =
                        view.update(cx, |v, cx| v.add_note_button(at, w, cx).into_any_element());
                    let mut layer = div()
                        .relative()
                        .size_full()
                        .child(button)
                        .into_any_element();
                    layer.layout_as_root(bounds.size.map(AvailableSpace::Definite), w, cx);
                    layer.prepaint_at(bounds.origin, w, cx);
                    floating = Some(layer);
                }
                let draft = prepaint_draft(&view, viewport, w, cx);
                if active {
                    view.update(cx, |v, cx| {
                        v.code_surface.content_top = Some(content_top);
                        v.center_search_result(viewport, draft.as_ref().map(|(_, b)| *b), w, cx);
                        v.sync_tree_after_layout(&cards, viewport, w, cx);
                    });
                }
                (rows, content_top, pinned, floating, draft, cards, backdrop)
            },
            |viewport, (rows, content_top, pinned, floating, draft, cards, backdrop), w, cx| {
                if let Some(mut rows) = rows {
                    paint_card_gaps(&cards, viewport, backdrop, w);
                    let bounds = Bounds::from_corners(
                        point(viewport.left(), content_top.min(viewport.bottom())),
                        viewport.bottom_right(),
                    );
                    w.with_content_mask(Some(ContentMask { bounds }), |w| rows.paint(w, cx));
                }
                w.with_content_mask(Some(ContentMask { bounds: viewport }), |w| {
                    if let Some(mut header) = pinned {
                        header.paint(w, cx);
                    }
                    for card in cards {
                        card.paint(backdrop, w);
                    }
                    if let Some(mut action) = floating {
                        action.paint(w, cx);
                    }
                    if let Some((mut editor, _)) = draft {
                        editor.paint(w, cx);
                    }
                    mask_corners(viewport, backdrop, w);
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn sync_tree_after_layout(
        &mut self,
        cards: &[CardFrame],
        viewport: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = cards.first().map(|card| card.file) else {
            return;
        };
        // The first frame after filtering can select a replacement file.
        // Later scrolling in this same layout should follow the diff as usual.
        let preserve_tree_scroll = self.filtered_layout.take() == Some(self.document_layout);
        if self.center_match.is_some() || self.active_file == Some(file) {
            return;
        }
        // A jump near the end can be clamped before the selected header reaches
        // the top. Keep that selection until the viewport moves away from the end.
        if let Some(last) = cards.last()
            && last.bounds.bottom() <= viewport.bottom() + px(0.5)
            && self.rows.last().is_some_and(|row| row.file() == last.file)
            && cards.iter().any(|card| Some(card.file) == self.active_file)
        {
            return;
        }
        // The tree has already painted. Only follow this header if its layout is still current.
        let layout = self.document_layout;
        let search = self
            .search_generation
            .load(std::sync::atomic::Ordering::Relaxed);
        let top = self.scroll.logical_scroll_top();
        let view = cx.entity().downgrade();
        w.defer(cx, move |_, cx| {
            let _ = view.update(cx, |v, cx| {
                let current = v.scroll.logical_scroll_top();
                if v.document_layout != layout
                    || v.center_match.is_some()
                    || v.search_generation
                        .load(std::sync::atomic::Ordering::Relaxed)
                        != search
                    || top.item_ix != current.item_ix
                    || top.offset_in_item != current.offset_in_item
                {
                    return;
                }
                let changed = v.sync_active_file(file, cx);
                if changed && !preserve_tree_scroll {
                    v.reveal_in_tree(file);
                }
            });
        });
    }

    // Measure a code jump at its final width before the list reads its offset.
    // Both File and Diff must paint the destination on the first frame.
    pub(crate) fn source_positioner(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.center_match.as_ref()?.jump.as_ref()?;
        let view = cx.entity();
        Some(
            canvas(
                move |bounds, w, cx| {
                    view.update(cx, |v, cx| v.center_search_result(bounds, None, w, cx))
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(crate) fn center_search_result(
        &mut self,
        viewport: Bounds<Pixels>,
        draft: Option<Bounds<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before_list = self.center_match.as_ref().is_some_and(|g| g.jump.is_some());
        #[cfg(test)]
        if !before_list {
            let top = self.document_scroll().logical_scroll_top();
            if let Some(frames) = &mut self.scroll_frames {
                frames.push(top);
            }
        }
        self.dismiss_scrolled_hover(cx);
        let Some(measure) = self.center_match.clone() else {
            return;
        };
        let row = measure.row;
        let row_bounds = if before_list {
            None
        } else {
            self.document_scroll().bounds_for_item(row)
        };
        let origin = row_bounds.map_or(viewport.origin, |bounds| bounds.origin);
        let available_space = size(
            AvailableSpace::Definite(viewport.size.width),
            AvailableSpace::MinContent,
        );
        // Measure in the same row layout as the list, without moving the live viewport
        // or registering the measuring row's hitboxes and focus targets.
        let rendered_start = measure.start.get().is_some();
        if !rendered_start || measure.bottom.get().is_none() {
            measure.start.set(None);
            measure.bottom.set(None);
            let saved_endpoint = self.selection_point.get();
            let visible_cells = self.code_surface.len();
            let _ = w.transact(|w| -> Result<(), ()> {
                w.with_element_namespace("find-measure", |w| {
                    let mut y = origin.y;
                    for index in row..=measure.last_row {
                        let mut element = self.document_row_element(index, w, cx);
                        let height = element.layout_as_root(available_space, w, cx).height;
                        if index == row || index == measure.last_row {
                            element.prepaint_at(point(origin.x, y), w, cx);
                        }
                        y += height;
                        if y - origin.y > viewport.size.height
                            && measure
                                .start
                                .get()
                                .is_some_and(|p| y - p.y > viewport.size.height)
                        {
                            break;
                        }
                    }
                });
                Err(())
            });
            self.selection_point.set(saved_endpoint);
            self.code_surface.truncate(visible_cells);
        }
        let Some(first) = measure.start.take() else {
            self.center_match = None;
            return;
        };
        let last = measure.bottom.take();
        let line_height = crate::interface::code_line_height(self.state.zoom);
        let mut inset = self
            .state
            .zoom
            .px(crate::cards::HEADER_HEIGHT + 2. * FLOATING_INSET)
            + if before_list && !self.find_open {
                px(0.)
            } else {
                self.find_height.get()
            };
        let mut bottom = viewport.bottom();
        if self.files.enabled {
            inset -= self.state.zoom.px(crate::cards::HEADER_HEIGHT);
        }
        if let Some(draft) = draft
            && first.x >= draft.left()
            && first.x <= draft.right()
            && let Some(anchor) = self.draft_row
        {
            let gap = self.state.zoom.px(FLOATING_INSET);
            if row < anchor {
                bottom -= draft.size.height + gap * 2.;
            } else {
                inset += draft.size.height + gap;
            }
        }
        let first = first.y;
        let available = (bottom - viewport.top() - inset).max(line_height);
        let end = last
            .filter(|end| *end >= first && *end - first <= available)
            .unwrap_or(first + line_height);
        let midpoint = (first + end) / 2.;
        if (measure.keep_visible
            && rendered_start
            && row_bounds.is_some()
            && first >= viewport.top() + inset
            && end <= bottom)
            || (rendered_start
                && row_bounds.is_some()
                && (midpoint - viewport.top() - inset - available / 2.).abs() <= px(1.))
        {
            self.center_match = None;
            return;
        }
        let offset = offset_from_row(row, midpoint - origin.y - inset - available / 2., |index| {
            self.row_height(
                index,
                (!before_list).then_some(self.document_scroll()),
                available_space,
                w,
                cx,
            )
        });
        if before_list {
            self.center_match = None;
            self.document_scroll().scroll_to(offset);
        } else {
            self.position_search(offset, w, cx);
        }
    }

    // Place this canvas before the list so its first prepaint uses the destination
    // offset, measured at the final width of the newly selected group.
    pub(crate) fn note_positioner(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        canvas(
            move |viewport, w, cx| {
                view.update(cx, |v, cx| {
                    if let Some(DiffReveal::Note(row)) = v.pending_reveal {
                        v.pending_reveal = None;
                        v.position_note(row, viewport, w, cx);
                    }
                });
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
    }

    fn position_note(
        &self,
        row: usize,
        viewport: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let space = size(
            AvailableSpace::Definite(viewport.size.width),
            AvailableSpace::MinContent,
        );
        let mut height = |index| self.row_height(index, None, space, w, cx);
        let header = self.state.zoom.px(crate::cards::HEADER_HEIGHT);
        let above = match self.rows[row] {
            Row::Note(..) => {
                // Center the card itself even when its bottom gap belongs to the next row.
                let extra = self
                    .state
                    .zoom
                    .px(FLOATING_INSET - self.note_bottom_inset(row));
                header + ((viewport.size.height - header - height(row) - extra) / 2.).max(px(0.))
            }
            Row::Header(_) => px(0.),
            _ => header,
        };
        self.scroll.scroll_to(offset_from_row(row, -above, height));
    }

    fn row_height(
        &self,
        index: usize,
        scroll: Option<&ListState>,
        space: Size<AvailableSpace>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pixels {
        scroll
            .and_then(|list| list.bounds_for_item(index))
            .map(|b| b.size.height)
            .unwrap_or_else(|| {
                self.document_row_element(index, w, cx)
                    .layout_as_root(space, w, cx)
                    .height
            })
    }

    fn document_row_element(&self, index: usize, w: &Window, cx: &Context<Self>) -> AnyElement {
        if self.files.enabled {
            self.source_row(index, cx)
        } else {
            self.diff_row(index, w, cx)
        }
        .into_any_element()
    }

    fn position_search(&self, offset: ListOffset, w: &mut Window, cx: &mut Context<Self>) {
        let request = self.center_match.clone();
        let view = cx.entity().downgrade();
        // Apply after prepaint: the list is still completing its current layout.
        w.defer(cx, move |w, cx| {
            let _ = view.update(cx, |v, cx| {
                if request
                    .as_ref()
                    .zip(v.center_match.as_ref())
                    .is_some_and(|(a, b)| std::rc::Rc::ptr_eq(a, b))
                {
                    v.center_match = None;
                    v.document_scroll().scroll_to(offset);
                    w.refresh();
                    cx.notify();
                }
            });
        });
    }

    pub(crate) fn scroll_diff_overlay(
        &mut self,
        e: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.enabled {
            return;
        }
        self.scroll.scroll_by(-e.delta.pixel_delta(px(20.)).y);
        cx.stop_propagation();
        cx.notify();
    }

    fn pinned_header(
        &self,
        card: &CardFrame,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let top = self.scroll.logical_scroll_top();
        let row = *self.rows.get(top.item_ix)?;
        let fi = row.file();
        if card.file != fi
            || self.collapsed.contains(&fi)
            || (matches!(row, Row::Header(_)) && top.offset_in_item <= px(0.))
        {
            return None;
        }
        let element = div()
            .id(("sticky", fi))
            .debug_selector(|| format!("sticky-{fi}"))
            .occlude()
            .w_full()
            .on_scroll_wheel(cx.listener(Self::scroll_diff_overlay))
            .child(self.file_header(fi, w, cx))
            .into_any_element();
        Some(element)
    }
}

// The cards paint their own backgrounds. Fill only the exposed strips between
// them and the space below the last card while the diff fades.
fn paint_card_gaps(cards: &[CardFrame], viewport: Bounds<Pixels>, backdrop: u32, w: &mut Window) {
    let mut paint = |top, bottom| {
        if bottom > top {
            let gap =
                Bounds::from_corners(point(viewport.left(), top), point(viewport.right(), bottom));
            w.paint_quad(fill(gap, rgb(backdrop)));
        }
    };
    let mut top = viewport.top();
    for card in cards {
        paint(top, card.bounds.top());
        top = card.bounds.bottom();
    }
    paint(top, viewport.bottom());
}

// A virtual list may not have measured the rows above an offscreen destination.
fn offset_from_row(
    mut row: usize,
    mut offset: Pixels,
    mut height: impl FnMut(usize) -> Pixels,
) -> ListOffset {
    while offset < px(0.) && row > 0 {
        row -= 1;
        offset += height(row);
    }
    ListOffset {
        item_ix: row,
        offset_in_item: offset.max(px(0.)),
    }
}

// The list owns a spacer at the draft's natural location. This layer owns the
// only input, so crossing a viewport edge never detaches its editing session.
fn prepaint_draft(
    view: &Entity<Viewer>,
    viewport: Bounds<Pixels>,
    w: &mut Window,
    cx: &mut App,
) -> Option<(AnyElement, Bounds<Pixels>)> {
    let (mut editor, frame, anchor) = view.update(cx, |v, cx| {
        let draft = v.inline_draft_layout(viewport.size.width)?;
        let inset = v.state.zoom.px(FLOATING_INSET);
        let find_space = (v.find_height.get() + inset) * v.find_slide.value();
        let top =
            viewport.top() + v.state.zoom.px(crate::cards::HEADER_HEIGHT) + inset + find_space;
        let frame = Bounds::from_corners(
            point(
                viewport.left() + draft.span.start,
                top.min(viewport.bottom() - inset),
            ),
            point(viewport.left() + draft.span.end, viewport.bottom() - inset),
        );
        let editor = v
            .composer(draft.note, frame.size.height, cx)
            .w(frame.size.width)
            .into_any_element();
        let ix = v
            .draft_row
            .unwrap_or_else(|| v.rows.partition_point(|r| r.file() < draft.file));
        let anchor = v
            .scroll
            .bounds_for_item(ix)
            .map(|b| b.top() + inset)
            .unwrap_or_else(|| {
                if ix < v.scroll.logical_scroll_top().item_ix {
                    frame.top()
                } else {
                    frame.bottom()
                }
            });
        Some((editor, frame, anchor))
    })?;
    let height = editor
        .layout_as_root(
            size(
                AvailableSpace::Definite(frame.size.width),
                AvailableSpace::MinContent,
            ),
            w,
            cx,
        )
        .height;
    let y = anchor.clamp(frame.top(), (frame.bottom() - height).max(frame.top()));
    let bounds = Bounds::new(point(frame.left(), y), size(frame.size.width, height));
    view.update(cx, |v, _| v.code_surface.protect_panel(bounds, frame, w));
    editor.prepaint_at(bounds.origin, w, cx);
    if !view.read(cx).files.enabled && view.read(cx).draft_height != height {
        let view = view.clone();
        let revision = view.read(cx).note_revision;
        w.defer(cx, move |_, cx| {
            view.update(cx, |v, cx| {
                if v.note_revision == revision
                    && !v.files.enabled
                    && v.inline_draft.is_some()
                    && v.draft_height != height
                {
                    v.draft_height = height;
                    if let Some(ix) = v.draft_row {
                        v.scroll.splice(ix..ix + 1, 1);
                    }
                    cx.notify();
                }
            })
        });
    }
    Some((editor, bounds))
}
