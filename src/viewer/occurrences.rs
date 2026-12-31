//! The last clicked or selected symbol owns these marks. Hover and layout invalidation
//! (including revealing folded lines) have independent lifetimes.
use super::*;
use crate::{
    lsp::{LanguageAdapter, Position, byte_at_utf16, install::Status},
    snapshot::Document,
};
use std::{ops::Range, sync::Weak};

const CLICK_DELAY: Duration = Duration::from_millis(75);

#[derive(Default)]
pub(super) struct Occurrences {
    generation: u64,
    active: Option<Lookup>,
}

struct Lookup {
    key: Pos,
    adapter: LanguageAdapter,
    index: Weak<Index>,
    state: LookupState,
}

enum LookupState {
    Pending { _task: Task<()> },
    Ready { session: Weak<()>, marks: Vec<Mark> },
}

pub(crate) struct Mark {
    pub line: usize,
    pub bytes: Range<usize>,
}

impl Occurrences {
    pub(super) fn clear(&mut self) {
        self.generation += 1;
        self.active = None;
    }

    pub(super) fn remove_server(&mut self, adapter: LanguageAdapter) {
        if self.active.as_ref().is_some_and(|a| a.adapter == adapter) {
            self.clear();
        }
    }

    fn reusable(&self, key: Pos, index: &Arc<Index>) -> bool {
        self.active.as_ref().is_some_and(|a| {
            a.key == key
                && a.index.as_ptr() == Arc::as_ptr(index)
                && match &a.state {
                    LookupState::Pending { .. } => true,
                    LookupState::Ready { session, .. } => session.strong_count() > 0,
                }
        })
    }
}

// Map directly to original patch line IDs, independent of the displayed rows.
// Only a complete revision has absolute LSP line numbers starting at zero.
fn marks_for_ranges(block: &crate::search::Block, ranges: &[Range<Position>]) -> Vec<Mark> {
    let mut marks: Vec<_> = ranges
        .iter()
        .filter_map(|range| {
            let row = range.start.line;
            let &(_, line) = block.rows.get(row)?;
            let text = &block.text[block.range(row)];
            let start = byte_at_utf16(text, range.start.utf16)?;
            let end = byte_at_utf16(text, range.end.utf16)?;
            (start < end).then_some(Mark {
                line,
                bytes: start..end,
            })
        })
        .collect();
    marks.sort_unstable_by_key(|m| (m.line, m.bytes.start, m.bytes.end));
    marks.dedup_by(|a, b| a.line == b.line && a.bytes == b.bytes);
    marks
}

impl Viewer {
    fn occurrence_index(&self) -> Option<&Arc<Index>> {
        if !self.files.enabled {
            return Some(&self.search_index);
        }
        match self.files.tab()?.document.as_ref()? {
            Document::Text(_, data) => Some(&data.index),
            _ => None,
        }
    }

    pub(crate) fn clear_occurrences(&mut self, cx: &mut Context<Self>) {
        if self.hover.occurrences.active.is_some() {
            self.hover.occurrences.clear();
            cx.notify();
        }
    }

    pub(crate) fn highlight_selection(&mut self, cx: &mut Context<Self>) {
        let word = self.selected_code_word(self.document_target(self.mode()));
        self.highlight_word(word, cx);
    }

    pub(crate) fn highlight_word(&mut self, word: Option<CodeWord>, cx: &mut Context<Self>) {
        let Some(word) = word else {
            self.clear_occurrences(cx);
            return;
        };
        let key = word.key;
        let index = self.occurrence_index().cloned();
        if index
            .as_ref()
            .is_some_and(|i| self.hover.occurrences.reusable(key, i))
        {
            return;
        }
        self.clear_occurrences(cx);
        let Some(index) = index else { return };
        let Some((symbol, _)) = self.symbol_for_word(word) else {
            return;
        };
        let adapter = word.adapter;
        let generation = self.hover.occurrences.generation;
        let delay = cx.background_executor().timer(CLICK_DELAY);
        let identity = Arc::downgrade(&index);
        let task = cx.spawn(async move |view, cx| {
            delay.await;
            let Ok(receiver) = view.update(cx, |v, cx| {
                if v.hover.occurrences.generation != generation {
                    return None;
                }
                // Ordinary clicks must not prompt for server setup.
                let Status::Ready(tools) = &v.language_servers[&adapter].read(cx).status else {
                    return None;
                };
                Some(v.hover.sessions.references(tools, symbol))
            }) else {
                return;
            };
            let result = if let Some(rx) = receiver
                && let Ok(Ok(reply)) = rx.recv().await
            {
                cx.background_executor()
                    .spawn(async move {
                        let [block] = index.0.get(key.file)?[key.side as usize].as_slice() else {
                            return None;
                        };
                        let marks = marks_for_ranges(block, &reply.ranges);
                        (!marks.is_empty()).then_some(LookupState::Ready {
                            session: reply.session,
                            marks,
                        })
                    })
                    .await
            } else {
                None
            };
            let _ = view.update(cx, |v, cx| {
                let state = &mut v.hover.occurrences;
                if state.generation != generation {
                    return;
                }
                if let (Some(active), Some(result)) = (&mut state.active, result) {
                    active.state = result;
                } else {
                    state.clear();
                }
                cx.notify();
            });
        });
        self.hover.occurrences.active = Some(Lookup {
            key,
            adapter,
            index: identity,
            state: LookupState::Pending { _task: task },
        });
    }

    pub(crate) fn occurrences_on_line(&self, pos: Pos, represented: Option<Side>) -> &[Mark] {
        let Some(active) = self.hover.occurrences.active.as_ref() else {
            return &[];
        };
        if active.key.file != pos.file
            || represented.is_some_and(|s| s != active.key.side)
            || self
                .occurrence_index()
                .is_none_or(|i| Arc::as_ptr(i) != active.index.as_ptr())
        {
            return &[];
        }
        let LookupState::Ready { marks, .. } = &active.state else {
            return &[];
        };
        let from = marks.partition_point(|m| m.line < pos.line);
        let rest = &marks[from..];
        &rest[..rest.partition_point(|m| m.line == pos.line)]
    }
}

#[cfg(test)]
mod tests {
    use super::{Position, marks_for_ranges};

    #[test]
    fn occurrences_use_utf16_columns_and_original_patch_rows() {
        let mut block = crate::search::Block::source("🦀count\ncount");
        block.rows[0].1 = 5;
        block.rows[1].1 = 10;
        let range = |line, utf16| {
            Position { line, utf16 }..Position {
                line,
                utf16: utf16 + 5,
            }
        };
        let marks = marks_for_ranges(
            &block,
            &[
                range(1, 0),
                range(0, 2),
                range(1, 0),
                range(0, 1),
                range(2, 0),
                range(1, 4),
            ],
        );
        assert_eq!(
            marks
                .iter()
                .map(|m| (m.line, m.bytes.clone()))
                .collect::<Vec<_>>(),
            [(5, 4..9), (10, 0..5)]
        );
    }
}
