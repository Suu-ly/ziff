use super::*;

impl Viewer {
    pub(crate) fn search(&mut self, query: &str, navigate: bool, cx: &mut Context<Self>) {
        let revisions = self.search_generation.clone();
        let generation = revisions.fetch_add(1, Ordering::Relaxed) + 1;
        self.center_match = None;
        let previous = navigate.then(|| self.hits.get(self.hit).cloned()).flatten();
        self.search_error = None;
        self.search_pending = false;
        if !navigate || query.is_empty() {
            self.hit = 0;
            self.hits = Results::default();
            if !self.files.enabled && !self.find_open && self.search_projection.take().is_some() {
                self.rebuild();
            }
        }
        if query.is_empty() {
            cx.notify();
            return;
        }
        let (shown, index) = if self.files.enabled {
            let Some(crate::snapshot::Document::Text(_, data)) =
                self.files.tab().and_then(|t| t.document.as_ref())
            else {
                cx.notify();
                return;
            };
            (vec![0], data.index.clone())
        } else {
            (self.shown.clone(), self.search_index.clone())
        };
        self.search_pending = true;
        let query = query.to_owned();
        let options = self.search_options;
        let origin = self
            .selection
            .map(|(a, b)| (a.file, a.line, a.byte).min((b.file, b.line, b.byte)))
            .or_else(|| {
                if self.files.enabled {
                    return Some((0, self.document_scroll().logical_scroll_top().item_ix, 0));
                }
                self.rows
                    .get(self.scroll.logical_scroll_top().item_ix)
                    .map(|r| {
                        let line = if let Row::Code(_, a, b) = r {
                            a.or(*b).unwrap_or(0)
                        } else {
                            0
                        };
                        (r.file(), line, 0)
                    })
            })
            .unwrap_or_default();
        #[cfg(test)]
        let gate = self.find_gate.take();
        let work = cx.background_executor().spawn(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }

            index.search_while(&shown, &query, options, || {
                revisions.load(Ordering::Relaxed) == generation
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |v, cx| {
                if v.search_generation.load(Ordering::Relaxed) != generation {
                    return;
                }
                v.search_pending = false;
                match result {
                    Ok(hits) => {
                        let same = previous.as_ref().and_then(|old| hits.continuation(old));
                        v.hit = same
                            .or_else(|| {
                                hits.iter()
                                    .position(|h| (h.file, h.first, h.start) >= origin)
                            })
                            .unwrap_or(0);
                        v.hits = hits;
                        if navigate {
                            v.reveal_hit(same.is_some(), cx);
                        }
                    }
                    Err(e) => {
                        v.hit = 0;
                        v.hits = Results::default();
                        v.search_error = Some(
                            e.to_string()
                                .lines()
                                .last()
                                .unwrap_or("Invalid regex")
                                .to_owned(),
                        )
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn reveal_hit(&mut self, keep_visible: bool, cx: &mut Context<Self>) {
        self.cancel_definition();
        let Some(hit) = self.hits.get(self.hit) else {
            return;
        };
        let (file, first, last, side) = (hit.file, hit.first, hit.last, hit.side);
        if self.files.enabled {
            self.files.reveal_active_file();
            self.set_file_svg_text(true, cx);
            self.measure_search_hit(first, last, keep_visible);
            cx.notify();
            return;
        }
        let range = first..last + 1;
        let projection_changed = self.reveal_search_projection(file, side, range.clone());
        let unfolded = self.reveal_original(file, range);
        let opened = self.collapsed.remove(&file);
        if projection_changed {
            self.rebuild();
        } else if opened || unfolded {
            self.rebuild_file(file);
        }
        let Some(row) = self.rows.iter().position(
            |r| matches!(r, Row::Code(f,a,b) if *f==file && (a==&Some(first) || b==&Some(first))),
        ) else {
            return;
        };
        self.pending_reveal = None;
        let last_row = if first == last {
            row
        } else {
            self.rows[row..].iter().position(|r| matches!(r, Row::Code(f,a,b) if *f==file && (a==&Some(last) || b==&Some(last)))).map_or(row, |i| row+i)
        };
        self.measure_search_hit(row, last_row, keep_visible);
        cx.notify();
    }
    fn measure_search_hit(&mut self, row: usize, last_row: usize, keep_visible: bool) {
        self.center_match = Some(Rc::new(MatchGeometry {
            row,
            last_row,
            keep_visible,
            ..Default::default()
        }));
    }
    pub(super) fn reveal_search_projection(
        &mut self,
        file: usize,
        side: Side,
        range: std::ops::Range<usize>,
    ) -> bool {
        if self
            .search_projection
            .as_ref()
            .is_some_and(|p| p.file == file && p.range == range)
        {
            return false;
        }
        let changed = self.search_projection.take().is_some();
        let f = &self.review.files[file];
        // Remember the hit even if a temporary draft projection already exposes it.
        if self.state.show_whitespace
            || !f
                .compact
                .as_ref()
                .is_some_and(|d| d.original_range_needed(range.clone(), side, &f.lines))
        {
            return changed;
        }
        self.search_projection = Some(RangeProjection {
            file,
            range,
            diff: None,
        });
        self.refresh_search_projection();
        if let Some(Anchor::Lines(anchor, first, last)) = self.inline_draft
            && anchor == file
        {
            self.reveal_original(file, first..last + 1);
        }
        true
    }
    pub(super) fn refresh_search_projection(&mut self) {
        let Some(search) = &mut self.search_projection else {
            return;
        };
        let mut ranges = vec![search.range.clone()];
        if let Some(note) = &self.note_projection
            && note.file == search.file
        {
            ranges.push(note.range.clone());
        }
        search.diff = crate::whitespace::WhitespaceDiff::with_reveal(
            &self.review.files[search.file],
            &ranges,
        )
        .unwrap_or_default();
    }
    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.search_pending && !self.hits.is_empty() {
            self.hit = (self.hit as isize + delta).rem_euclid(self.hits.len() as isize) as usize;
            self.reveal_hit(false, cx)
        }
    }
    pub fn show_find(&mut self, seed: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_picker(w, cx);
        self.commit_swatches();
        self.diff_menu = None;
        self.cancel_definition();
        if self.panel_slide.is_open() && self.panel_covers_find(w) {
            self.close_panel(w, cx);
        }
        self.find_open = true;
        self.fit_workspace_inputs(w, cx);
        self.find_slide
            .set_animated(true, self.state.animations.floating);
        if let Some(text) = &seed {
            let query = if self.search_options.regex {
                regex::escape(text)
            } else {
                text.clone()
            };
            if self.ui.find.read(cx).value().as_str() != query {
                self.set_field(self.ui.find.clone(), query, w, cx);
            }
        }
        self.ui.find.update(cx, |input, cx| {
            if seed.is_some() {
                use gpui_component::input::RopeExt;
                let end = input.text().offset_to_position(input.text().len());
                input.set_cursor_position(end, w, cx);
            } else {
                input.focus(w, cx);
            }
        });
        cx.notify();
    }
    pub fn invoke_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_loading(LoadTrigger::Repository) {
            return;
        }
        let has_selection = self.selected_diff.is_some()
            || self
                .selection
                .is_some_and(|(anchor, caret)| anchor != caret);
        let seed = if has_selection && self.focused_field(w, cx).is_none() {
            self.selected_code().filter(|text| !text.is_empty())
        } else {
            None
        };
        self.show_find(seed, w, cx);
    }
    pub fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        if !self.files.enabled && self.search_projection.take().is_some() {
            self.rebuild();
        }

        self.find_slide
            .set_animated(false, self.state.animations.floating);
        self.set_field(self.ui.find.clone(), "", w, cx);
        if self.return_focus.as_ref() == Some(&self.ui.find.read(cx).focus_handle(cx)) {
            self.return_focus = None;
        }
        w.focus(&self.focus);
        cx.notify();
    }
    pub fn dismiss_find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.find_open
            || self.picker.is_some()
            || self.open_swatches.is_some()
            || self.ui.note.read(cx).focus_handle(cx).is_focused(w)
        {
            return false;
        }
        self.close_find(w, cx);
        true
    }
}
