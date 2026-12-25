use crate::syntax::pages::{Key, PageJob, PageRows, Pages, Trees};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::syntax::{DiffJob, DiffTokens, SharedCache};

#[derive(Default)]
pub(crate) struct Highlighting {
    tables: Vec<Option<DiffTokens>>,
    viewport: Viewport,
    pub(super) cache: SharedCache,
    task: Option<Task<()>>,
    queue: std::collections::BTreeSet<usize>,
}

impl Highlighting {
    pub(super) fn pause(&mut self) {
        self.task = None;
        self.viewport.cancel();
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
        if let Some(source) = self.table(file, side).and_then(|t| t.paged.as_ref())
            && let Some(number) = side.number(line)
        {
            return self.viewport.pages.line(source, number - 1);
        }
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

struct VisiblePage {
    rows: PageRows,
    index: Arc<Index>,
    file: usize,
    side: usize,
}

#[derive(Default)]
struct Viewport {
    pages: Pages,
    trees: Trees,
    pending: Vec<VisiblePage>,
    running: Option<(Key, Arc<AtomicBool>)>,
}

impl Viewport {
    fn cancel(&mut self) {
        if let Some((_, stop)) = &self.running {
            stop.store(true, Ordering::Relaxed);
        }
        self.pending.clear();
        self.pages.set_visible(Vec::new());
    }

    // GPUI requests each displayed row during layout. Coalesce the requests
    // before choosing work, so a second visible page never cancels the first.
    fn request(&mut self, page: VisiblePage) -> bool {
        if let Some(existing) = self
            .pending
            .iter_mut()
            .find(|p| p.rows.key == page.rows.key)
        {
            existing.rows.merge(&page.rows);
            return false;
        }
        self.pending.push(page);
        self.pending.len() == 1
    }

    fn next_request(&mut self) -> Option<VisiblePage> {
        let requests = std::mem::take(&mut self.pending);
        self.pages
            .set_visible(requests.iter().map(|p| p.rows.clone()).collect());
        if let Some((key, stop)) = &self.running {
            if !requests.iter().any(|p| p.rows.key == *key) {
                stop.store(true, Ordering::Relaxed);
            }
            return None;
        }
        requests
            .into_iter()
            .find(|p| self.pages.needs_work(&p.rows))
    }
}

impl Highlighting {
    pub(crate) fn file_tokens<'a>(
        &'a self,
        files: &'a crate::snapshot::Workspace,
        row: usize,
    ) -> &'a [(std::ops::Range<usize>, usize)] {
        if let Some(source) = files.highlight_table().and_then(|t| t.paged.as_ref()) {
            self.viewport.pages.line(source, row)
        } else {
            files.tokens(row)
        }
    }
}

impl Viewer {
    pub(crate) fn request_file_page(&mut self, line: usize, w: &Window, cx: &mut Context<Self>) {
        let Some(source) = self.files.highlight_table().and_then(|t| t.paged.as_ref()) else {
            return;
        };
        let Some(crate::snapshot::Document::Text(_, data)) =
            self.files.tab().and_then(|t| t.document.as_ref())
        else {
            return;
        };
        if !source.exhausted()
            && self.syntax.viewport.request(VisiblePage {
                rows: PageRows::new(source, line),
                index: data.index.clone(),
                file: 0,
                side: 1,
            })
        {
            cx.defer_in(w, |v, _, cx| v.highlight_viewport(cx));
        }
    }

    pub(crate) fn request_diff_page(&mut self, ix: usize, w: &Window, cx: &mut Context<Self>) {
        let Row::Code(file, a, b) = self.rows[ix] else {
            return;
        };
        for (side, index) in [(Side::Base, a.or(b)), (Side::Source, b.or(a))] {
            let Some(source) = self.syntax.table(file, side).and_then(|t| t.paged.as_ref()) else {
                continue;
            };
            if source.exhausted() {
                continue;
            }
            let Some(number) = index.and_then(|i| side.number(&self.review.files[file].lines[i]))
            else {
                continue;
            };
            let page = VisiblePage {
                rows: PageRows::new(source, number - 1),
                index: self.search_index.clone(),
                file,
                side: usize::from(side == Side::Source),
            };
            if self.syntax.viewport.request(page) {
                cx.defer_in(w, |v, _, cx| v.highlight_viewport(cx));
            }
        }
    }

    fn highlight_viewport(&mut self, cx: &mut Context<Self>) {
        let viewport = &mut self.syntax.viewport;
        let Some(request) = viewport.next_request() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        viewport.running = Some((request.rows.key.clone(), stop.clone()));
        let mut trees = std::mem::take(&mut viewport.trees);
        let work = cx.background_spawn(async move {
            let block = &request.index.0[request.file][request.side][0];
            let result = trees.render(PageJob {
                key: request.rows.key,
                block,
                cancelled: &stop,
            });
            (trees, result)
        });
        cx.spawn(async move |view, cx| {
            let (trees, page) = work.await;
            let _ = view.update(cx, |v, cx| {
                let viewport = &mut v.syntax.viewport;
                let cancelled = viewport
                    .running
                    .take()
                    .is_some_and(|(_, stop)| stop.load(Ordering::Relaxed));
                viewport.trees = trees;
                if let Some(page) = page
                    && !cancelled
                {
                    viewport.pages.insert(page);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
