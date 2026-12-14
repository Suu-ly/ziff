use super::*;
use crate::syntax::{DiffJob, DiffTokens, SharedCache};

#[derive(Default)]
pub(crate) struct Highlighting {
    tables: Vec<Option<DiffTokens>>,
    pub(super) cache: SharedCache,
    task: Option<Task<()>>,
    queue: std::collections::BTreeSet<usize>,
}

impl Highlighting {
    pub(super) fn pause(&mut self) {
        self.task = None;
    }

    pub(super) fn reset(&mut self, count: usize) -> Vec<Option<DiffTokens>> {
        self.pause();
        std::mem::replace(&mut self.tables, (0..count).map(|_| None).collect())
    }

    pub(crate) fn table(&self, file: usize, side: Side) -> Option<&crate::syntax::HighlightTable> {
        self.tables.get(file)?.as_ref()?.table(side)
    }
    pub(crate) fn tokens(
        &self,
        file: usize,
        side: Side,
        line: &git::Line,
    ) -> &[(std::ops::Range<usize>, usize)] {
        self.tables
            .get(file)
            .and_then(Option::as_ref)
            .map_or(&[], |t| t.line(side, line))
    }
}

impl Viewer {
    // Select one job at a time so a scroll or filter change can reprioritize
    // the very next file. No GPUI handles cross the worker boundary.
    fn next_highlight(&self) -> Option<usize> {
        let top = self
            .scroll
            .logical_scroll_top()
            .item_ix
            .min(self.rows.len());
        let queue = &self.syntax.queue;
        if queue.is_empty() {
            return None;
        }
        let visible = self.rows[top..].iter().take(100).map(|r| r.file());
        if let Some(i) = visible.into_iter().find(|i| {
            queue.contains(i) && !self.collapsed.contains(i) && !self.previews.showing(*i)
        }) {
            return Some(i);
        }
        let first = self.rows.get(top).map_or(0, |r| r.file());
        queue
            .range(first..)
            .next()
            .into_iter()
            .chain(queue.range(..first).next_back())
            .min_by_key(|i| i.abs_diff(first))
            .copied()
    }

    pub(super) fn queue_highlights(&mut self, cx: &mut Context<Self>) {
        self.syntax.queue = self
            .shown
            .iter()
            .copied()
            .chain(self.note_file)
            .filter(|&i| self.syntax.tables[i].is_none() && !self.review.files[i].lines.is_empty())
            .collect();
        self.schedule_highlights(cx);
    }

    pub(super) fn schedule_highlights(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.syntax.task.is_some() {
            return;
        }
        let Some(file) = self.next_highlight() else {
            return;
        };
        let f = &self.review.files[file];
        let job = DiffJob {
            index: self.search_index.clone(),
            file,
            paths: [f.before.clone(), f.path.clone()],
            versions: f.versions.clone(),
        };
        let cache = self.syntax.cache.clone();
        let generation = self.generation;
        let task = cx.background_spawn(async move { job.run(&cache) });
        self.syntax.task = Some(cx.spawn(async move |view, cx| {
            let tables = task.await;
            let _ = view.update(cx, |v, cx| {
                if v.generation != generation {
                    return;
                }
                v.syntax.tables[file] = Some(tables);
                v.syntax.queue.remove(&file);
                v.syntax.task = None;
                let top = v.scroll.logical_scroll_top().item_ix;
                if !v.files.enabled && v.rows.iter().skip(top).take(100).any(|r| r.file() == file) {
                    cx.notify();
                }
                v.schedule_highlights(cx);
            });
        }));
    }
}
