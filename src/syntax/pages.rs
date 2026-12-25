//! Large documents publish independent pages. The UI owns only completed
//! results. A worker owns the bounded syntax tree cache during each query.
use super::{
    Grammar,
    engine::{self, Budget, Request},
};
use crate::{git::Tokens, search::Block};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tree_sitter::Tree;

const ROWS: usize = 96;
const MAX_WINDOW: usize = 128 * 1024;
const MAX_INPUT: usize = 12 * 1024 * 1024;
const MAX_TREE_NODES: usize = 1_600_000;
const MAX_TOKEN_BYTES: usize = 16 * 1024 * 1024;
const MAX_PAGES: usize = 128;
const _: () = assert!(ROWS <= u128::BITS as usize);

pub(crate) struct Source {
    grammar: &'static Grammar,
    exhausted: AtomicBool,
}

impl Source {
    pub(super) fn new(grammar: &'static Grammar) -> Arc<Self> {
        Arc::new(Self {
            grammar,
            exhausted: AtomicBool::new(false),
        })
    }
    pub(crate) fn exhausted(&self) -> bool {
        self.exhausted.load(Ordering::Relaxed)
    }
}

// A source belongs to one cached (blob, language profile) pair. Pointer
// equality also keeps uncommitted versions with no Git object ID distinct.
#[derive(Clone)]
pub(crate) struct Key {
    source: Arc<Source>,
    start: usize,
}
impl Key {
    pub(crate) fn new(source: &Arc<Source>, line: usize) -> Self {
        Self {
            source: source.clone(),
            start: line / ROWS * ROWS,
        }
    }
    fn covers(&self, source: &Arc<Source>, line: usize) -> bool {
        self.start == line / ROWS * ROWS && Arc::ptr_eq(&self.source, source)
    }
}
impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.covers(&other.source, other.start)
    }
}

// A folded diff can display several disconnected rows from the same page.
#[derive(Clone, PartialEq)]
pub(crate) struct PageRows {
    pub key: Key,
    mask: u128,
}

impl PageRows {
    pub fn new(source: &Arc<Source>, line: usize) -> Self {
        Self {
            key: Key::new(source, line),
            mask: 1 << (line % ROWS),
        }
    }

    pub fn merge(&mut self, other: &Self) {
        debug_assert!(self.key == other.key);
        self.mask |= other.mask;
    }
}

pub(crate) struct Page {
    key: Key,
    lines: Vec<Tokens>,
    bytes: usize,
    retained: u128,
}

impl Page {
    fn new(key: Key, lines: Vec<Tokens>) -> Self {
        let bytes = lines.capacity() * size_of::<Tokens>()
            + lines.iter().map(Self::token_bytes).sum::<usize>();
        Self {
            key,
            lines,
            bytes,
            retained: u128::MAX,
        }
    }

    fn token_bytes(line: &Tokens) -> usize {
        line.capacity() * size_of::<(std::ops::Range<usize>, usize)>()
    }

    fn keep_visible(&mut self, rows: &PageRows) {
        self.retained &= rows.mask;
        for (i, line) in self.lines.iter_mut().enumerate() {
            if self.retained & (1 << i) == 0 {
                self.bytes -= Self::token_bytes(line);
                *line = Vec::new();
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Pages {
    entries: VecDeque<Page>,
    bytes: usize,
    visible: Vec<PageRows>,
    deferred: Vec<Key>,
}
impl Pages {
    // Include hits as well as misses. A completed job triggers layout again,
    // which must not restart rejected work for the same set of rows.
    pub fn set_visible(&mut self, rows: Vec<PageRows>) {
        if self.visible.len() != rows.len() || !rows.iter().all(|r| self.visible.contains(r)) {
            self.deferred.clear();
            self.visible = rows;
        }
    }

    pub fn needs_work(&self, rows: &PageRows) -> bool {
        !self.deferred.contains(&rows.key)
            && !self
                .entries
                .iter()
                .any(|p| p.key == rows.key && rows.mask & !p.retained == 0)
    }

    #[cfg(test)]
    pub fn contains(&self, key: &Key) -> bool {
        self.entries.iter().any(|p| p.key == *key)
    }
    pub fn line(&self, source: &Arc<Source>, line: usize) -> &[(std::ops::Range<usize>, usize)] {
        self.entries
            .iter()
            .rev()
            .find(|p| p.key.covers(source, line))
            .and_then(|p| p.lines.get(line - p.key.start))
            .map_or(&[], Vec::as_slice)
    }
    fn fits(&self, page: &Page) -> bool {
        self.entries.len() < MAX_PAGES && self.bytes + page.bytes <= MAX_TOKEN_BYTES
    }

    fn remove(&mut self, index: usize) -> Page {
        let page = self.entries.remove(index).unwrap();
        self.bytes -= page.bytes;
        page
    }

    fn make_room(&mut self, page: &mut Page) {
        while !self.fits(page) {
            let Some(index) = self
                .entries
                .iter()
                .position(|entry| !self.visible.iter().any(|rows| rows.key == entry.key))
            else {
                break;
            };
            self.remove(index);
        }
        if self.fits(page) || self.entries.len() == MAX_PAGES {
            return;
        }
        // All remaining pages are on screen. Drop speculative rows before
        // giving up on a visible row, without invalidating other visible hits.
        if let Some(rows) = self.visible.iter().find(|r| r.key == page.key) {
            page.keep_visible(rows);
        }
        for entry in &mut self.entries {
            if self.bytes + page.bytes <= MAX_TOKEN_BYTES {
                break;
            }
            if let Some(rows) = self.visible.iter().find(|r| r.key == entry.key) {
                self.bytes -= entry.bytes;
                entry.keep_visible(rows);
                self.bytes += entry.bytes;
            }
        }
    }

    fn store(&mut self, page: Page) {
        self.bytes += page.bytes;
        self.entries.push_back(page);
    }

    pub fn insert(&mut self, mut page: Page) {
        let previous = self
            .entries
            .iter()
            .position(|p| p.key == page.key)
            .map(|i| self.remove(i));
        self.make_room(&mut page);
        if self.fits(&page) {
            self.store(page);
        } else {
            self.deferred.push(page.key);
            if let Some(previous) = previous {
                self.store(previous);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Trees {
    entries: VecDeque<(Arc<Source>, Tree)>,
    nodes: usize,
}
impl Trees {
    fn tree(&mut self, source: &Arc<Source>, request: &Request) -> Option<Tree> {
        if let Some(i) = self
            .entries
            .iter()
            .position(|(s, _)| Arc::ptr_eq(s, source))
        {
            let entry = self.entries.remove(i)?;
            let tree = entry.1.clone();
            self.entries.push_back(entry);
            return Some(tree);
        }
        let tree = engine::parse(request)?;
        let nodes = tree.root_node().descendant_count();
        if nodes <= MAX_TREE_NODES {
            while self.nodes + nodes > MAX_TREE_NODES || self.entries.len() >= 8 {
                self.nodes -= self.entries.pop_front()?.1.root_node().descendant_count();
            }
            self.nodes += nodes;
            self.entries.push_back((source.clone(), tree.clone()));
        }
        Some(tree)
    }

    pub fn render(&mut self, job: PageJob) -> Option<Page> {
        let PageJob {
            block,
            key,
            cancelled,
        } = job;
        let source = &key.source;
        if cancelled.load(Ordering::Relaxed) || source.exhausted() {
            return None;
        }
        // Parsing is subject to a separate deadline from querying. A cold
        // grammar compile is paid once, not charged to every small viewport.
        source.grammar.rules();
        let budget = Budget::new(cancelled, Duration::from_millis(1200));
        let request = Request {
            source: &block.text,
            grammar: source.grammar,
            budget: &budget,
        };
        let tree = (block.text.len() <= MAX_INPUT)
            .then(|| self.tree(source, &request))
            .flatten();
        let Some(tree) = tree else {
            if !cancelled.load(Ordering::Relaxed) {
                source.exhausted.store(true, Ordering::Relaxed);
            }
            return None;
        };
        let budget = Budget::new(cancelled, Duration::from_millis(150));
        let end = (key.start + ROWS).min(block.rows.len());
        let mut lines = Vec::with_capacity(ROWS);
        let mut row = key.start;
        while row < end && !budget.stopped() {
            let first = block.range(row);
            if first.len() > MAX_WINDOW {
                // A minified line must not suppress the rest of the page.
                lines.push(Vec::new());
                row += 1;
                continue;
            }
            let mut next = row + 1;
            while next < end && block.range(next).end - first.start <= MAX_WINDOW {
                next += 1;
            }
            let request = Request {
                source: &block.text,
                grammar: source.grammar,
                budget: &budget,
            };
            lines.extend(engine::query(block, &tree, request, row..next));
            row = next;
        }
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let page = Page::new(key, lines);
        // Remember an over-budget page as plain to avoid a redraw/retry loop.
        if page.bytes > MAX_TOKEN_BYTES / 8 {
            return Some(Page::new(page.key, Vec::new()));
        }
        Some(page)
    }
}

pub(crate) struct PageJob<'a> {
    pub block: &'a Block,
    pub key: Key,
    pub cancelled: &'a AtomicBool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::GRAMMARS;

    fn dense_page(key: Key) -> Page {
        // 96 rows with capacity for 512 spans each. Fourteen pages fit.
        let lines = (0..ROWS)
            .map(|_| {
                let mut line = Tokens::with_capacity(512);
                line.push((0..1, 1));
                line
            })
            .collect();
        Page::new(key, lines)
    }

    fn fill_view(pages: &mut Pages, rows: &[PageRows]) -> usize {
        for jobs in 0..=rows.len() {
            pages.set_visible(rows.to_vec());
            let Some(request) = rows.iter().find(|r| pages.needs_work(r)) else {
                return jobs;
            };
            pages.insert(dense_page(request.key.clone()));
            assert!(pages.bytes <= MAX_TOKEN_BYTES && pages.entries.len() <= MAX_PAGES);
            assert_eq!(
                pages.bytes,
                pages.entries.iter().map(|p| p.bytes).sum::<usize>()
            );
        }
        panic!("unchanged viewport scheduled duplicate work");
    }

    #[test]
    fn sparse_hunks_keep_both_sides_and_reload_trimmed_rows_on_scroll() {
        let sources = [
            Source::new(&GRAMMARS["json"]),
            Source::new(&GRAMMARS["json"]),
        ];
        let mut rows = Vec::new();
        for start in (0..8).map(|i| i * ROWS) {
            for source in &sources {
                let mut request = PageRows::new(source, start);
                request.merge(&PageRows::new(source, start + ROWS - 1));
                rows.push(request);
            }
        }
        let mut pages = Pages::default();
        assert_eq!(fill_view(&mut pages, &rows), 16);
        for request in &rows {
            let key = &request.key;
            for line in [key.start, key.start + ROWS - 1] {
                assert!(!pages.line(&key.source, line).is_empty());
            }
        }
        let trimmed = pages
            .entries
            .iter()
            .find(|p| p.retained != u128::MAX)
            .unwrap();
        let new_row = PageRows::new(&trimmed.key.source, trimmed.key.start + 1);
        assert_eq!(fill_view(&mut pages, std::slice::from_ref(&new_row)), 1);
        assert!(
            !pages
                .line(&new_row.key.source, new_row.key.start + 1)
                .is_empty()
        );
    }

    #[test]
    fn excess_visible_pages_wait_until_the_view_changes() {
        let source = Source::new(&GRAMMARS["json"]);
        let mut rows = (0..16)
            .map(|i| PageRows {
                key: Key::new(&source, i * ROWS),
                mask: u128::MAX,
            })
            .collect::<Vec<_>>();
        let mut pages = Pages::default();
        assert_eq!(fill_view(&mut pages, &rows), 16);
        assert_eq!(pages.entries.len(), 14);
        rows.reverse();
        assert_eq!(fill_view(&mut pages, &rows), 0);
        assert_eq!(fill_view(&mut pages, &rows[..2]), 2);
        assert!(rows[..2].iter().all(|r| pages.contains(&r.key)));
    }
}
