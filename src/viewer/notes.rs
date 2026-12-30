use super::*;

pub(crate) struct InlineDraftLayout<'a> {
    pub file: usize,
    pub note: &'a Note,
    pub span: std::ops::Range<Pixels>,
}

/// A removed card keeps its place before the next live note. It never
/// participates in editing, navigation, export or the persisted review.
pub(crate) struct NoteExit {
    pub before: usize,
    pub note: Note,
    pub anchor: Option<Anchor>,
    pub copied: bool,
    pub heights: [Option<Pixels>; 2],
    pub slide: Slide,
    resolved_fraction: f32,
}

impl NoteExit {
    pub fn fraction(&self, resolved: bool, now: Instant) -> f32 {
        // Both clips may be visible if deletion interrupted a transfer.
        let share = if resolved {
            self.resolved_fraction
        } else {
            1. - self.resolved_fraction
        };
        share * self.slide.value_at(now) as f32
    }
}

// Capture the updated revision, path and surrounding context for a new note.
fn relocated_selection(review: &Review, note: &Note, anchor: Anchor) -> Option<Note> {
    let Anchor::Lines(file, first, last) = anchor else {
        return Some(Note::for_file(review, anchor.file()));
    };
    let pos = |line, byte| Pos {
        file,
        side: note.side,
        line,
        byte,
    };
    // A selection of just the newline has equal display columns.
    let end = if first == last && note.start_col == note.end_col {
        review.files[file].lines[last].selection_end()
    } else {
        note.end_col
    };
    Note::from_range(review, pos(first, note.start_col), pos(last, end))
}

impl Viewer {
    pub(super) fn note_row(&self, index: usize, anchor: Anchor) -> Option<usize> {
        let card = Row::Note(anchor.file(), index);
        if let Some(row) = self.rows.iter().position(|r| *r == card) {
            return Some(row);
        }
        // Resolved notes have no inline card. Keep their original destination.
        match anchor {
            Anchor::File(file) => self.rows.iter().position(|row| *row == Row::Header(file)),
            Anchor::Lines(file, first, _) => self.rows.iter().position(|row| {
                matches!(row, Row::Code(f, a, b)
                    if *f == file && (*a == Some(first) || *b == Some(first)))
            }),
        }
    }

    // Each card owns its top gap. Only the last card adds a bottom gap.
    pub(crate) fn note_bottom_inset(&self, row: usize) -> f32 {
        match self.rows.get(row + 1) {
            Some(Row::Note(..) | Row::Draft(_)) => 0.,
            _ => FLOATING_INSET,
        }
    }

    pub(crate) fn split_note(&self, file: usize, note: &Note) -> bool {
        !note.whole_file && self.state.split && !self.review.files[file].whole()
    }

    // Use the same column for placing the editor and deciding whether the
    // docked tree would push any of it past the visible edge.
    pub(crate) fn inline_draft_layout(&self, width: Pixels) -> Option<InlineDraftLayout<'_>> {
        let file = self.visible_inline_draft()?.file();
        let (_, note) = self.draft.as_ref()?;
        let inset = self.state.zoom.px(FLOATING_INSET);
        let half = width / 2.;
        let column = if !self.split_note(file, note) {
            px(0.)..width
        } else if note.side == Side::Source {
            half..width
        } else {
            px(0.)..half
        };
        Some(InlineDraftLayout {
            file,
            note,
            span: column.start + inset..column.end - inset,
        })
    }

    // Changing groups hides the editor with its file. Keep the draft and undo
    // history alive, and never reveal a file from a different group.
    pub(crate) fn visible_inline_draft(&self) -> Option<Anchor> {
        self.inline_draft
            .filter(|a| self.groups.filter.includes(a.file()))
    }

    pub(super) fn discard_collapsed_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.ui.note.read(cx).focus_handle(cx).is_focused(w) {
            self.focus_after_note_edit(w);
        }
        self.discard_note_draft();
        self.set_field(self.ui.note.clone(), "", w, cx);
    }

    // Keep the input entity (including its undo history) alive. Only remap the
    // draft that's still open when the comparison finishes, since Cancel can
    // dismiss it while the worker is running.
    pub(super) fn refresh_note_draft(&mut self, mapped: Option<&refresh::MappedRefresh>) {
        let Some((index, note, anchor)) = self.refreshed_draft(mapped) else {
            self.draft = None;
            self.inline_draft = None;
            return;
        };
        if self.inline_draft.is_some_and(|previous| previous != anchor) {
            self.collapsed.remove(&anchor.file());
        }
        self.draft = Some((index, note));
        self.inline_draft = self.inline_draft.map(|_| anchor);
    }

    fn refreshed_draft(
        &self,
        mapped: Option<&refresh::MappedRefresh>,
    ) -> Option<(Option<usize>, Note, Anchor)> {
        let (index, note) = self.draft.as_ref()?;
        if !note.belongs(&self.review, self.session.as_ref()) {
            return None;
        }
        let Some(index) = *index else {
            let previous_file = self.inline_draft?.file();
            let file = match mapped {
                Some(mapping) => mapping.file_by_path(previous_file)?,
                None => previous_file,
            };
            let anchor = note.locate_in_file(&self.review, file)?;
            let relocated = relocated_selection(&self.review, note, anchor)?;
            return Some((None, relocated, anchor));
        };

        // The provider can change both the slot and the path of a comment.
        let index = match &note.origin {
            Some(origin) => self
                .state
                .notes
                .iter()
                .position(|n| n.origin.as_ref().is_some_and(|o| o.id == origin.id))?,
            None => index,
        };
        let current = self.state.notes.get(index)?;
        let anchor = self.anchors.get(index).copied().flatten()?;
        let hidden_by_resolution = self.inline_draft.is_none()
            && !note.resolved
            && current.resolved
            && !self.resolved_slide.is_open();
        if hidden_by_resolution || current.side != note.side {
            return None;
        }
        let original = if note.origin.is_some() {
            note.locate_in_file(&self.review, anchor.file())?
        } else {
            note.locate(&self.review)?
        };
        (original == anchor).then(|| (Some(index), current.clone(), anchor))
    }

    pub(super) fn rebuild_notes(&mut self, cx: &mut Context<Self>) {
        let changed = self.sync_draft_reveal(FilterChange::Preferences);
        if let Some(Anchor::Lines(file, _, last)) = self.visible_inline_draft() {
            // The editor follows the last line. Keep folds inside the selection intact.
            self.reveal_original(file, last..last + 1);
        }
        self.rebuild();
        if changed {
            self.tree.follow(self.active_file);
            self.queue_highlights(cx);
        }
    }

    // The filtered list (and hence the search results and totals) stays unchanged.
    pub(super) fn sync_draft_reveal(&mut self, change: FilterChange) -> bool {
        if self
            .draft_reveal
            .as_ref()
            .is_some_and(|r| Some(r.anchor) == self.inline_draft)
        {
            return false;
        }
        let previous_file = self.note_file;
        if let Some(reveal) = self.draft_reveal.take() {
            self.note_file = reveal.previous_file;
            self.replace_note_projection(reveal.previous_projection);
        }
        if let Some(anchor) = self.visible_inline_draft() {
            self.prepare_inline_draft(anchor, change);
        }
        if previous_file == self.note_file {
            return false;
        }
        if self
            .active_file
            .is_some_and(|file| !self.displays_diff_file(file))
        {
            self.active_file = self.note_file.or_else(|| self.shown.first().copied());
        }
        self.update_sidebar();
        true
    }

    fn prepare_inline_draft(&mut self, anchor: Anchor, change: FilterChange) {
        let file = anchor.file();
        let hidden = self.shown.binary_search(&file).is_err();
        if hidden && matches!(change, FilterChange::NewComparison) {
            self.draft = None;
            self.inline_draft = None;
            return;
        }
        let Some((_, note)) = &self.draft else {
            return;
        };
        if self.projects_note(anchor) {
            return;
        }
        let projection = self.note_projection_for(anchor, note.side);
        if projection.is_none() && (!hidden || self.note_file == Some(file)) {
            return;
        }
        self.draft_reveal = Some(DraftReveal {
            anchor,
            previous_file: self.note_file.replace(file),
            previous_projection: self.replace_note_projection(projection),
        });
    }

    pub(super) fn reset_note_layout(&mut self) {
        self.note_transfers.clear();
        self.note_exits.clear();
        self.note_sizes.clear();
    }

    pub fn delete_note(&mut self, i: usize, cx: &mut Context<Self>) {
        let note = self.state.notes.remove(i);
        if let Some(origin) = &note.origin {
            self.state.deleted_imports.insert(origin.id.clone());
        }
        self.remove_panel_card(i, note, cx.background_executor().now());
        self.reindex_notes(i);
        self.notes_changed(cx);
    }

    fn remove_panel_card(&mut self, i: usize, note: Note, now: Instant) {
        // Earlier exits at this boundary came before the newly removed card.
        let slot = self.note_exits.partition_point(|exit| exit.before <= i);
        for exit in &mut self.note_exits[slot..] {
            exit.before -= 1;
        }
        if self.page != Page::Notes || !note.belongs(&self.review, self.session.as_ref()) {
            return;
        }
        let resolved_fraction = self
            .note_transfers
            .get(&i)
            .map_or(if note.resolved { 1. } else { 0. }, |slide| {
                slide.value_at(now) as f32
            });
        let mut slide = Slide::note_transfer(true);
        slide.set_at(false, now);
        self.note_exits.insert(
            slot,
            NoteExit {
                before: i,
                note,
                anchor: self.anchors[i],
                copied: self.copied.contains_key(&Some(i)),
                heights: [false, true]
                    .map(|section| self.note_sizes.get(&(i, section)).map(|s| s.height)),
                slide,
                resolved_fraction,
            },
        );
    }

    fn reindex_notes(&mut self, removed: usize) {
        let remap = |i: usize| (i != removed).then(|| if i > removed { i - 1 } else { i });
        self.note_transfers = self
            .note_transfers
            .drain()
            .filter_map(|(i, slide)| Some((remap(i)?, slide)))
            .collect();
        self.note_sizes = self
            .note_sizes
            .drain()
            .filter_map(|((i, section), size)| Some(((remap(i)?, section), size)))
            .collect();
        self.copied = self
            .copied
            .drain()
            .filter_map(|(key, token)| match key {
                Some(i) => Some((Some(remap(i)?), token)),
                None => Some((None, token)),
            })
            .collect();
        if let Some((Some(edited), _)) = &mut self.draft {
            if let Some(i) = remap(*edited) {
                *edited = i;
            } else {
                self.draft = None;
                self.inline_draft = None;
            }
        }
    }
}
