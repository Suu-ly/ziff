//! Keep file identities separate from the transient row indices of a comparison.
use super::*;
use crate::{groups::Scope, navigation::ReviewPaths, position::TextAnchor};

pub(super) struct Refresh {
    head: String,
    base: String,
    scope: Option<Scope>,
    paths: ReviewPaths,
    reading: Option<Reading>,
    versions: String,
    tab: Option<(PathBuf, String)>,
    anchor: Option<TextAnchor>,
}

pub(super) struct MappedRefresh {
    // Old file index -> new file index. Removed files have no destination.
    files: Vec<Option<FileMatch>>,
    pub(super) moved_tab: Option<(PathBuf, PathBuf)>,
    reading: Option<Reading>,
    line: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileMatch {
    Path(usize),
    Blob(usize),
}

impl FileMatch {
    fn index(self) -> usize {
        match self {
            Self::Path(index) | Self::Blob(index) => index,
        }
    }
}

pub(super) struct Viewport {
    file: Option<usize>,
    row: Row,
    offset: Pixels,
    line: Option<usize>,
    preceding: usize,
}

#[derive(Clone, Copy)]
struct Reading {
    first: Row,
    row: Row,
    preceding: usize,
}

fn code(row: Row) -> Option<usize> {
    match row {
        Row::Code(_, left, right) => right.or(left),
        _ => None,
    }
}

impl Refresh {
    pub(super) fn capture(view: &Viewer) -> Self {
        let reading = view.reading_row();
        let row = reading.map(|r| r.row);
        let file = row.map(|r| &view.review.files[r.file()]);
        let anchor =
            row.and_then(|r| TextAnchor::capture(file?, &view.search_index.0[r.file()], code(r)?));
        Self {
            head: view.review.head.clone(),
            base: view.review.base.clone(),
            scope: view.groups.scope.clone(),
            paths: view.review_paths.clone(),
            tab: view.files.tab().and_then(|tab| {
                let oid = view.files.entry(&tab.path)?.oid.clone();
                Some((tab.path.clone(), oid))
            }),
            reading,
            versions: file.map(|f| f.versions.clone()).unwrap_or_default(),
            anchor,
        }
    }

    // Identical snapshots can come from different worktrees. Only reuse the
    // mounted files and filters when the checkout still owns the same groups.
    pub(super) fn can_reuse(&self, review: &Review) -> bool {
        self.head == review.head
            && self.base == review.base
            && self.scope.as_ref() == Some(&Scope::for_review(review, None))
    }

    // Run on the comparison worker while the previous review is still usable.
    pub(super) fn map(
        self,
        review: &Review,
        index: &Index,
        current: impl Fn() -> bool,
    ) -> MappedRefresh {
        let mut paths = HashMap::with_capacity(review.files.len());
        for (i, file) in review.files.iter().enumerate() {
            paths.insert(&file.path, i);
        }
        for (i, file) in review
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.status == 'R')
        {
            paths.entry(&file.before).or_insert(i);
        }
        let mut files: Vec<_> = self
            .paths
            .iter()
            .map(|(path, before)| {
                paths
                    .get(path)
                    .or_else(|| before.as_ref().and_then(|p| paths.get(p)))
                    .copied()
                    .map(FileMatch::Path)
            })
            .collect();
        // An addition can move between two commits without appearing as a
        // rename against the merge base. Reject duplicates and pre-existing paths.
        let moved_blob = |oid: &str| {
            let mut matches = review
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.status == 'A' && source_blob(&f.versions) == Some(oid));
            let (id, _) = matches.next()?;
            (matches.next().is_none() && !files.contains(&Some(FileMatch::Path(id)))).then_some(id)
        };
        let moved_tab = self.tab.and_then(|(path, oid)| {
            let id = paths.get(&path).copied().or_else(|| moved_blob(&oid))?;
            let to = &review.files[id].path;
            (path != *to).then(|| (path, to.clone()))
        });
        if let Some(reading) = self.reading
            && files[reading.row.file()].is_none()
        {
            files[reading.row.file()] = source_blob(&self.versions)
                .and_then(moved_blob)
                .map(FileMatch::Blob);
        }
        let line = self.reading.and_then(|reading| {
            let row = reading.row;
            let id = files[row.file()]?.index();
            let file = &review.files[id];
            if file.versions == self.versions {
                return code(row);
            }
            self.anchor?.locate(file, &index.0[id], current)
        });
        MappedRefresh {
            files,
            moved_tab,
            reading: self.reading,
            line,
        }
    }
}

fn source_blob(versions: &str) -> Option<&str> {
    versions
        .split_ascii_whitespace()
        .nth(3)
        .filter(|oid| !oid.bytes().all(|b| b == b'0'))
}

pub(super) fn default_collapsed(review: &Review) -> HashSet<usize> {
    review
        .files
        .iter()
        .enumerate()
        .filter_map(|(i, file)| file.is_unchanged_rename().then_some(i))
        .collect()
}

impl MappedRefresh {
    // Identical contents can restore a viewport, but cannot identify a draft's file.
    pub(super) fn file_by_path(&self, old: usize) -> Option<usize> {
        match self.files.get(old)? {
            Some(FileMatch::Path(index)) => Some(*index),
            _ => None,
        }
    }

    pub(super) fn apply(
        &self,
        view: &mut Viewer,
        review: &mut Review,
        w: &mut Window,
        cx: &mut Context<Viewer>,
    ) -> Option<Viewport> {
        let mut collapsed = default_collapsed(review);
        for (old, new) in self.files.iter().enumerate() {
            let Some(id) = new.map(FileMatch::index) else {
                continue;
            };
            let previous = &view.review.files[old];
            let file = &mut review.files[id];
            // Use the new default when a move gains or loses edits.
            let unchanged_rename = file.is_unchanged_rename();
            if previous.is_unchanged_rename() != unchanged_rename {
                if unchanged_rename && view.inline_draft.is_some_and(|a| a.file() == old) {
                    view.discard_collapsed_draft(w, cx);
                }
                continue;
            }
            if view.collapsed.contains(&old) {
                collapsed.insert(id);
            } else {
                collapsed.remove(&id);
            }
            file.restore_expansions(previous);
        }
        view.collapsed = collapsed;
        // Navigation during a slow load supersedes the anchor sent to the worker.
        let top = view.scroll.logical_scroll_top();
        let (reading, line) = if let Some(reading) = self.reading
            && view.rows.get(top.item_ix) == Some(&reading.first)
        {
            (reading, self.line)
        } else {
            let latest = view.reading_row()?;
            (latest, code(latest.row))
        };
        Some(Viewport {
            file: self.files[reading.row.file()].map(FileMatch::index),
            row: reading.row,
            line,
            preceding: reading.preceding,
            offset: top.offset_in_item,
        })
    }

    fn neighbor(&self, old: usize, shown: &[usize]) -> Option<usize> {
        self.files[old + 1..]
            .iter()
            .chain(self.files[..old].iter().rev())
            .flatten()
            .map(|file| file.index())
            .find(|id| shown.binary_search(id).is_ok())
            .or_else(|| shown.first().copied())
    }
}

impl Viewer {
    fn reading_row(&self) -> Option<Reading> {
        let top = self.scroll.logical_scroll_top().item_ix;
        let first = *self.rows.get(top)?;
        if matches!(
            first,
            Row::Header(_) | Row::Gap(..) | Row::Image(_) | Row::Info(_)
        ) {
            return Some(Reading {
                first,
                row: first,
                preceding: 0,
            });
        }
        // The sticky header covers some measured rows. Keep them above the
        // visible anchor so wrapped code stays at its fractional pixel offset.
        let edge = self
            .code_surface
            .content_top
            .filter(|_| !self.files.enabled);
        for (n, &row) in self.rows[top..].iter().enumerate() {
            if row.file() != first.file() {
                break;
            }
            if code(row).is_some()
                && !edge.is_some_and(|y| {
                    self.scroll
                        .bounds_for_item(top + n)
                        .is_some_and(|bounds| bounds.bottom() <= y)
                })
            {
                return Some(Reading {
                    first,
                    row,
                    preceding: n,
                });
            }
        }
        Some(Reading {
            first,
            row: first,
            preceding: 0,
        })
    }

    pub(super) fn restore_viewport(&mut self, mapped: &MappedRefresh, viewport: Viewport) {
        let same = viewport
            .file
            .filter(|id| self.shown.binary_search(id).is_ok());
        let Some(file) = same.or_else(|| mapped.neighbor(viewport.row.file(), &self.shown)) else {
            return;
        };
        let start = self.rows.partition_point(|r| r.file() < file);
        let end = self.rows.partition_point(|r| r.file() <= file);
        let target = same.and_then(|_| viewport.row_in(&self.rows[start..end]));
        self.scroll.scroll_to(ListOffset {
            item_ix: start + target.unwrap_or(0).saturating_sub(viewport.preceding),
            offset_in_item: if target.is_some() {
                viewport.offset
            } else {
                px(0.)
            },
        });
        self.active_file = Some(file);
        self.tree.follow(Some(file));
    }

    pub(super) fn reveal_viewport(&mut self, viewport: &Viewport) {
        if let (Some(id), Some(line)) = (viewport.file, viewport.line)
            && line < self.review.files[id].lines.len()
            && !self.collapsed.contains(&id)
        {
            self.reveal_original(id, line..line + 1);
        }
    }
}

impl Viewport {
    fn row_in(&self, rows: &[Row]) -> Option<usize> {
        match self.row {
            Row::Header(_) => Some(0),
            Row::Image(_) => rows.iter().position(|r| matches!(r, Row::Image(_))),
            Row::Info(_) => rows.iter().position(|r| matches!(r, Row::Info(_))),
            Row::Gap(_, id) => rows
                .iter()
                .position(|r| matches!(r, Row::Gap(_, i) if *i == id)),
            Row::End(_) => rows.len().checked_sub(1),
            _ => closest_code_row(rows, self.line?),
        }
    }
}

fn closest_code_row(rows: &[Row], line: usize) -> Option<usize> {
    // Whole files usually have only the header before their code.
    for i in [line, line + 1] {
        if rows.get(i).copied().and_then(code) == Some(line) {
            return Some(i);
        }
    }
    let mut closest = None;
    let mut distance = usize::MAX;
    for (i, &row) in rows.iter().enumerate() {
        if let Row::Code(_, a, b) = row {
            for id in a.into_iter().chain(b) {
                if id == line {
                    return Some(i);
                }
                if id.abs_diff(line) < distance {
                    closest = Some(i);
                    distance = id.abs_diff(line);
                }
            }
        }
    }
    closest
}
