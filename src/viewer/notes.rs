use super::*;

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

impl Viewer {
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
