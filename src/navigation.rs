use crate::{
    git::{Branch, File, Review, ReviewHead, RevisionPins},
    history::Commit,
};
use gpui::{FocusHandle, Pixels, ScrollHandle, Size, point, px, size};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    borrow::Cow,
    cell::Cell,
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

pub const TREE_ROW_HEIGHT: f32 = 32.;
pub const TREE_BOTTOM_GAP: f32 = 8.;
pub const PICKER_ROW_HEIGHT: f32 = 44.;

pub fn displayed_files(filtered: &[usize], note_file: Option<usize>) -> Cow<'_, [usize]> {
    if let Some(file) = note_file
        && let Err(position) = filtered.binary_search(&file)
    {
        let mut files = filtered.to_vec();
        files.insert(position, file);
        return Cow::Owned(files);
    }
    Cow::Borrowed(filtered)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub added: usize,
    pub removed: usize,
}

#[derive(Default)]
struct Directory {
    children: BTreeMap<OsString, Directory>,
    files: Vec<usize>,
    counts: LineCounts,
}

#[derive(Clone)]
pub enum Entry {
    Directory {
        path: PathBuf,
        label: String,
        expanded: bool,
        counts: LineCounts,
    },
    File(usize),
}

pub struct TreeRow {
    pub depth: usize,
    pub entry: Entry,
}

/// Transferable tree contents. The GPUI list handle is created only at installation.
#[derive(Default)]
pub struct PreparedTree {
    matches: Vec<usize>,
    rows: Vec<TreeRow>,
    visible_files: HashMap<usize, usize>,
    root: Directory,
}

impl PreparedTree {
    pub fn from_paths<'a>(
        paths: impl Iterator<Item = &'a Path>,
        expanded: &HashSet<PathBuf>,
    ) -> Self {
        let mut tree = Self::default();
        for (i, path) in paths.enumerate() {
            tree.root.insert(i, path, LineCounts::default());
            tree.matches.push(i);
        }
        tree.flatten(expanded, true);
        tree
    }

    fn flatten(&mut self, toggled: &HashSet<PathBuf>, initially_closed: bool) {
        self.rows.clear();
        self.root
            .flatten(Path::new(""), 0, toggled, initially_closed, &mut self.rows);
        self.visible_files.clear();
        self.visible_files
            .extend(
                self.rows
                    .iter()
                    .enumerate()
                    .filter_map(|(ix, row)| match row.entry {
                        Entry::File(id) => Some((id, ix)),
                        Entry::Directory { .. } => None,
                    }),
            );
    }
}

#[derive(Default)]
pub struct FileTree {
    pub(crate) keyboard_row: Option<usize>,
    pub show_whitespace: bool,
    zoom: crate::zoom::Zoom,
    pub row_sizes: Rc<Vec<Size<Pixels>>>,
    pub matching_count: usize,
    contents: PreparedTree,
    toggled_folders: Arc<HashSet<PathBuf>>,
    initially_closed: bool,
    pending_reveal: Cell<Option<usize>>,
}

impl FileTree {
    pub fn with_folder_state(&self) -> Self {
        Self {
            toggled_folders: self.toggled_folders.clone(),
            initially_closed: self.initially_closed,
            ..Default::default()
        }
    }

    pub fn rows(&self) -> &[TreeRow] {
        &self.contents.rows
    }
    pub fn matches(&self) -> &[usize] {
        &self.contents.matches
    }
    pub fn expanded_folders(&self) -> Arc<HashSet<PathBuf>> {
        self.toggled_folders.clone()
    }
    pub fn set_zoom(&mut self, zoom: crate::zoom::Zoom) {
        if self.zoom != zoom {
            self.zoom = zoom;
            self.row_sizes = Default::default();
            self.update_sizes();
        }
    }
    pub fn update(&mut self, files: &[File], shown: &[usize], note_file: Option<usize>) {
        self.contents.root = Directory::default();
        self.matching_count = shown.len();
        self.contents.matches = displayed_files(shown, note_file).into_owned();
        for &id in &self.contents.matches {
            let f = &files[id];
            let temporarily_revealed = Some(id) == note_file && shown.binary_search(&id).is_err();
            let contribution = if !temporarily_revealed && !f.binary {
                let (added, removed) = f.counts(self.show_whitespace);
                LineCounts { added, removed }
            } else {
                LineCounts::default()
            };
            self.contents.root.insert(id, &f.path, contribution);
        }
        self.flatten();
    }
    pub fn take_contents(&mut self) -> PreparedTree {
        std::mem::take(&mut self.contents)
    }
    pub fn install(&mut self, contents: PreparedTree) {
        self.keyboard_row = None;
        self.pending_reveal.set(None);
        self.initially_closed = true;
        self.matching_count = contents.matches.len();
        self.contents = contents;
        self.update_sizes();
    }
    fn flatten(&mut self) {
        self.keyboard_row = None;
        self.contents
            .flatten(&self.toggled_folders, self.initially_closed);
        self.update_sizes();
    }
    fn update_sizes(&mut self) {
        if self.row_sizes.len() != self.rows().len() {
            let mut sizes = vec![size(px(0.), self.zoom.px(TREE_ROW_HEIGHT)); self.rows().len()];
            if let Some(last) = sizes.last_mut() {
                last.height += self.zoom.px(TREE_BOTTOM_GAP);
            }
            self.row_sizes = Rc::new(sizes);
        }
    }

    pub fn toggle(&mut self, dir: &Path) {
        let toggled = Arc::make_mut(&mut self.toggled_folders);
        if !toggled.remove(dir) {
            toggled.insert(dir.to_owned());
        }
        self.flatten();
    }

    pub fn visible_row(&self, id: usize) -> Option<usize> {
        self.contents.visible_files.get(&id).copied()
    }

    pub(crate) fn move_keyboard_row(&mut self, key: &str) -> Option<usize> {
        let index = self.keyboard_row?;
        let rows = self.rows();
        let row = rows.get(index)?;
        let next = match (key, &row.entry) {
            ("up", _) => index.saturating_sub(1),
            ("down", _) => (index + 1).min(rows.len() - 1),
            (
                "right",
                Entry::Directory {
                    expanded: false,
                    path,
                    ..
                },
            )
            | (
                "left",
                Entry::Directory {
                    expanded: true,
                    path,
                    ..
                },
            )
            | ("enter", Entry::Directory { path, .. }) => {
                self.toggle(&path.clone());
                index
            }
            ("right", Entry::Directory { .. })
                if rows
                    .get(index + 1)
                    .is_some_and(|child| child.depth > row.depth) =>
            {
                index + 1
            }
            ("left", _) => rows[..index]
                .iter()
                .rposition(|r| r.depth < row.depth)
                .unwrap_or(index),
            _ => return None,
        };
        self.keyboard_row = Some(next);
        Some(next)
    }

    // Resolve the row only once the tree is mounted. A later selection
    // supersedes an earlier one, even when the sidebar was hidden.
    pub fn take_reveal_row(&self) -> Option<usize> {
        self.visible_row(self.pending_reveal.take()?)
    }
    pub fn follow(&self, file: Option<usize>) {
        self.pending_reveal.set(file);
    }
    pub fn reveal(&mut self, id: usize, path: &Path) -> Option<usize> {
        self.follow(Some(id));
        if let Some(row) = self.visible_row(id) {
            return Some(row);
        }
        if self.matches().binary_search(&id).is_err() {
            return None;
        }
        let mut changed = false;
        let toggled = Arc::make_mut(&mut self.toggled_folders);
        for parent in path.ancestors().skip(1) {
            changed |= if self.initially_closed {
                toggled.insert(parent.to_owned())
            } else {
                toggled.remove(parent)
            };
        }
        if changed {
            self.flatten();
        }
        self.visible_row(id)
    }
}

impl Directory {
    fn insert(&mut self, id: usize, path: &Path, contribution: LineCounts) {
        let mut dir = self;
        if let Some(parent) = path.parent() {
            for component in parent.iter() {
                dir = dir.children.entry(component.into()).or_default();
                dir.counts.added += contribution.added;
                dir.counts.removed += contribution.removed;
            }
        }
        dir.files.push(id);
    }

    fn flatten(
        &self,
        parent: &Path,
        depth: usize,
        toggled_folders: &HashSet<PathBuf>,
        initially_closed: bool,
        rows: &mut Vec<TreeRow>,
    ) {
        for (name, child) in &self.children {
            let mut label = PathBuf::from(name);
            let mut dir = child;
            while dir.files.is_empty() && dir.children.len() == 1 {
                let (component, next) = dir.children.first_key_value().unwrap();
                label.push(component);
                dir = next;
            }
            let path = parent.join(&label);
            let expanded = toggled_folders.contains(&path) == initially_closed;
            rows.push(TreeRow {
                depth,
                entry: Entry::Directory {
                    path: path.clone(),
                    label: label.to_string_lossy().into_owned(),
                    expanded,
                    counts: dir.counts,
                },
            });
            if expanded {
                dir.flatten(&path, depth + 1, toggled_folders, initially_closed, rows);
            }
        }
        rows.extend(self.files.iter().map(|&id| TreeRow {
            depth,
            entry: Entry::File(id),
        }));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RefSide {
    Source,
    Target,
}

impl RefSide {
    pub fn remote_head(self, review: &Review) -> Option<&ReviewHead> {
        let remote = &review.remote;
        match self {
            Self::Source => remote.source.as_ref(),
            Self::Target => remote.target.as_ref(),
        }
    }

    pub fn branch_matcher(self, review: &Review) -> impl Fn(&Branch) -> bool {
        let remote = self.remote_head(review);
        let tracking = remote
            .and_then(|head| head.branch.as_ref())
            .map(|b| b.tracking_ref());
        move |branch| match remote {
            Some(_) => tracking.as_ref() == Some(&branch.full),
            None => branch.fetch.is_none() && branch.name == self.name(review),
        }
    }

    pub fn is_current_branch(self, review: &Review, branch: &Branch) -> bool {
        self.branch_matcher(review)(branch)
    }

    pub fn name(self, review: &Review) -> &str {
        match self {
            Self::Source => &review.source,
            Self::Target => &review.target,
        }
    }
    pub fn caption(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Target => "Target",
        }
    }
    pub fn pin(self, pins: &RevisionPins) -> Option<&str> {
        match self {
            Self::Source => pins.source.as_deref(),
            Self::Target => pins.target.as_deref(),
        }
    }
    pub fn set_pin(self, pins: &mut RevisionPins, pin: Option<String>) {
        *match self {
            Self::Source => &mut pins.source,
            Self::Target => &mut pins.target,
        } = pin;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerKind {
    Files,
    External,
    Branch(RefSide),
    Commit(RefSide),
}

impl PickerKind {
    pub fn segment(self) -> Option<usize> {
        match self {
            Self::Files | Self::External => None,
            Self::Branch(RefSide::Source) => Some(0),
            Self::Commit(RefSide::Source) => Some(1),
            Self::Branch(RefSide::Target) => Some(2),
            Self::Commit(RefSide::Target) => Some(3),
        }
    }
    pub fn row_height(self) -> f32 {
        if matches!(self, Self::Commit(_)) {
            60.
        } else {
            PICKER_ROW_HEIGHT
        }
    }
}

pub struct CommitChoice<'a> {
    pub commit: &'a Commit,
    pub pinned_sha: Option<&'a str>,
}

pub type ReviewPaths = Arc<[(PathBuf, Option<PathBuf>)]>;

pub enum Candidates {
    Snapshot(Arc<[crate::snapshot::Entry]>),
    Changes(ReviewPaths, Vec<usize>),
    Branches(Arc<[Branch]>),
    Commits {
        items: Arc<[Commit]>,
        first_is_latest: bool,
        worktree: Option<usize>,
    },
}
impl Candidates {
    pub fn rank(self, query: &str, current: impl Fn() -> bool) -> Vec<usize> {
        match self {
            Self::Snapshot(entries) => rank_paths(
                0..entries.len(),
                query,
                |i| (&entries[i].path, None),
                current,
            ),
            Self::Changes(paths, shown) => rank_paths(
                shown.into_iter(),
                query,
                |i| (&paths[i].0, paths[i].1.as_deref()),
                current,
            ),
            Self::Branches(refs) => matching_branches(&refs, query, current),
            Self::Commits {
                items,
                first_is_latest,
                worktree,
            } => {
                let mut ids = matching_commits(&items, first_is_latest, query, current);
                if let Some(id) = worktree
                    && crate::git::WORKTREE_LABEL
                        .to_ascii_lowercase()
                        .contains(&query.to_ascii_lowercase())
                {
                    ids.insert(0, id);
                }
                ids
            }
        }
    }
}

#[derive(Default)]
pub struct PendingMatch {
    pub token: Arc<()>,
    pub steps: Vec<isize>,
    pub enter: bool,
    pub preserve_page: bool,
}

#[derive(Clone, Copy)]
pub struct PickerLayout {
    /// Height of any message scrolling above the rows, including its own padding.
    pub notice_height: Pixels,
    pub row_height: Pixels,
    pub gap: Pixels,
    pub viewport: Pixels,
}

impl PickerLayout {
    pub fn row_top(self, index: usize) -> Pixels {
        self.notice_height + self.gap + self.row_height * index
    }

    pub fn content_height(self, count: usize) -> Pixels {
        if count == 0 {
            self.notice_height
        } else {
            self.row_top(count) + self.gap
        }
    }

    fn visible_rows(self, offset: Pixels, count: usize) -> Range<usize> {
        // GPUI rounds the content and viewport edges independently at layout.
        let max = (self.content_height(count) - self.viewport).max(px(0.));
        let offset = offset.clamp(px(0.), max);
        let top = offset - self.row_top(0);
        let start = ((top - px(1.)).max(px(0.)) / self.row_height).floor() as usize;
        let end = ((top + self.viewport + px(1.)) / self.row_height).ceil() as usize;
        start.min(count)..end.min(count)
    }

    fn reveal(self, index: usize, offset: Pixels, target: Reveal) -> Pixels {
        let top = self.row_top(index);
        let at_top = top - self.gap;
        let at_bottom = top + self.row_height + self.gap - self.viewport;
        if matches!(target, Reveal::Nearest) && at_bottom <= offset && offset <= at_top {
            return offset;
        }
        match target {
            Reveal::Center => top + (self.row_height - self.viewport) / 2.,
            Reveal::Nearest => offset.max(at_bottom).min(at_top),
        }
    }
}

#[derive(Clone, Copy)]
enum Reveal {
    Center,
    Nearest,
}

pub enum BranchDiscovery {
    Loading,
    Refreshing,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PickerVersion {
    pub session: u64,
    pub results: u64,
}

// Working files can change without a new commit. Their counts live only
// for the open picker, independently of the shared branch history.
pub(crate) enum WorktreeRow {
    Pending(PathBuf),
    Loading(Arc<()>),
    Ready(Option<(usize, usize)>),
}

pub struct FilePicker {
    pub(crate) version: PickerVersion,
    pub pending: Option<PendingMatch>,
    pub edge: crate::motion::ScrollEdge,
    pub kind: PickerKind,
    pub branches: Arc<[Branch]>,
    pub requests: Vec<crate::integration::ReviewChoice>,
    pub review_error: Option<String>,
    // Keep mounted row indices paired with their original branches until ranking finishes.
    pub incoming_branches: Option<Arc<[Branch]>>,
    pub discovering: Option<BranchDiscovery>,
    pub branch_warning: Option<String>,
    pub commits: Arc<[Commit]>,
    pub first_is_latest: bool,
    pub worktree: Option<WorktreeRow>,
    pub default_results: Arc<[usize]>,
    // The unfiltered revision lists are in candidate order. Search results are not.
    pub current_revision: Option<usize>,
    navigated: bool,
    pub loading_history: bool,
    pub history_message: Option<String>,
    pub counts: Rc<HashMap<usize, Option<(usize, usize)>>>,
    pub loading_counts: bool,
    pub results: Arc<[usize]>,
    pub selected: usize,
    pub return_focus: Option<FocusHandle>,
    pub scroll: ScrollHandle,
    last_row_height: Cell<Pixels>,
    pending_reveal: Cell<Option<Reveal>>,
}

impl FilePicker {
    pub fn new(return_focus: Option<FocusHandle>) -> Self {
        Self {
            version: PickerVersion::default(),
            pending: None,
            kind: PickerKind::Files,
            branches: Default::default(),
            requests: Vec::new(),
            review_error: None,
            incoming_branches: None,
            discovering: None,
            branch_warning: None,
            commits: Default::default(),
            first_is_latest: true,
            worktree: None,
            default_results: Default::default(),
            current_revision: None,
            navigated: false,
            loading_history: false,
            history_message: None,
            counts: Default::default(),
            loading_counts: false,
            results: Default::default(),
            selected: 0,
            edge: Default::default(),
            return_focus,
            scroll: ScrollHandle::new(),
            last_row_height: Cell::default(),
            pending_reveal: Cell::default(),
        }
    }
    pub fn show_discovery_spinner(&self) -> bool {
        matches!(self.discovering, Some(BranchDiscovery::Loading))
    }

    pub fn branch_candidates(&self) -> &Arc<[Branch]> {
        self.incoming_branches.as_ref().unwrap_or(&self.branches)
    }

    pub fn apply_branch_results(&mut self, branches: Arc<[Branch]>, ids: Arc<[usize]>) {
        let selected = self
            .results
            .get(self.selected)
            .map(|&id| &self.branches[id].full);
        self.selected = selected
            .and_then(|full| ids.iter().position(|&id| branches[id].full == *full))
            .unwrap_or_else(|| self.selected.min(ids.len().saturating_sub(1)));
        self.branches = branches;
        self.publish_results(ids);
    }

    #[cfg(test)]
    pub fn search_branches(&mut self, query: &str) {
        self.set_results(matching_branches(
            self.branch_candidates(),
            query.trim(),
            || true,
        ));
    }
    // Keep Git history and count cache IDs stable. The extra row is ordered
    // before commit 0 but has no entry in either collection.
    pub fn worktree_row(&self) -> Option<usize> {
        self.worktree.as_ref().map(|_| self.commits.len())
    }

    pub fn line_counts(&self, id: usize) -> Option<Option<(usize, usize)>> {
        if self.worktree_row() == Some(id) {
            match self.worktree.as_ref()? {
                WorktreeRow::Ready(counts) => Some(*counts),
                _ => None,
            }
        } else {
            self.counts.get(&id).copied()
        }
    }

    // Commit zero follows the branch even when found by SHA or subject.
    pub fn commit_choice(&self, id: usize) -> CommitChoice<'_> {
        let commit = &self.commits[id];
        CommitChoice {
            commit,
            pinned_sha: (id != 0 || !self.first_is_latest).then_some(commit.sha.as_str()),
        }
    }

    pub fn show_all(&mut self) {
        if let Some(branches) = self.incoming_branches.take() {
            self.branches = branches;
        }
        self.reset_results(self.default_results.clone());
        self.navigated = false;
        if let Some(index) = self.current_revision {
            self.selected = match self.worktree_row() {
                Some(row) if index == row => 0,
                Some(_) => index + 1,
                None => index,
            };
            self.pending_reveal.set(Some(Reveal::Center));
        }
    }

    pub fn set_results(&mut self, results: Vec<usize>) {
        if let Some(branches) = self.incoming_branches.take() {
            self.branches = branches;
        }
        self.reset_results(results.into());
    }
    fn reset_results(&mut self, results: Arc<[usize]>) {
        self.pending = None;
        self.publish_results(results);
        self.selected = 0;
        self.scroll.set_offset(Default::default());
        self.pending_reveal.set(None);
    }

    // Keep the mounted page usable during background ranking. Only publishing
    // a replacement changes the meaning of a row, even for reused default IDs.
    fn publish_results(&mut self, results: Arc<[usize]>) {
        self.version.results += 1;
        self.results = results;
    }

    pub fn show_review_error(&mut self, message: String) {
        self.review_error = Some(message);
        self.pending_reveal.set(None);
        self.scroll.set_offset(Default::default());
    }

    pub fn begin_review_submission(&mut self, choice: Option<usize>) {
        self.review_error = None;
        if !self.requests.is_empty() {
            self.selected = choice.unwrap_or(self.selected);
            self.pending_reveal.set(Some(Reveal::Nearest));
        } else {
            self.scroll.set_offset(Default::default());
        }
    }

    pub fn awaiting_current_branch(&self) -> bool {
        !self.navigated && self.current_revision.is_none() && self.scroll.offset().y == px(0.)
    }

    pub fn prepare_viewport(&self, layout: PickerLayout) -> Range<usize> {
        if layout.viewport <= px(0.) || self.results.is_empty() {
            return 0..0;
        }
        // Preserve the logical page through zoom and the entrance animation.
        let previous = self.last_row_height.replace(layout.row_height);
        let current = -self.scroll.offset().y;
        let mut offset = current;
        if previous > px(0.) && previous != layout.row_height {
            offset *= layout.row_height / previous;
        }
        if let Some(target) = self.pending_reveal.take() {
            let max = (layout.content_height(self.results.len()) - layout.viewport).max(px(0.));
            offset = layout
                .reveal(self.selected, offset, target)
                .clamp(px(0.), max);
        }
        if offset != current {
            self.scroll.set_offset(point(px(0.), -offset));
        }
        layout.visible_rows(offset, self.results.len())
    }

    pub fn step(&mut self, delta: isize) {
        self.navigated = true;
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.results.len().saturating_sub(1));
        if !self.results.is_empty() {
            self.pending_reveal.set(Some(Reveal::Nearest));
        }
    }
}

fn matching_branches(refs: &[Branch], query: &str, current: impl Fn() -> bool) -> Vec<usize> {
    if query.is_empty() {
        return (0..refs.len()).collect();
    }
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let mut scratch = Vec::new();
    // Git supplies each group in recency order. Search only narrows it.
    refs.iter()
        .enumerate()
        .take_while(|(i, _)| i % 128 != 0 || current())
        .filter_map(|(i, branch)| {
            pattern
                .score(Utf32Str::new(&branch.name, &mut scratch), &mut matcher)
                .map(|_| i)
        })
        .collect()
}

fn matching_commits(
    commits: &[Commit],
    first_is_latest: bool,
    query: &str,
    current: impl Fn() -> bool,
) -> Vec<usize> {
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut scratch = Vec::new();
    let latest =
        first_is_latest && !commits.is_empty() && "latest".starts_with(&query.to_lowercase());
    let mut ranked: Vec<_> = commits
        .iter()
        .enumerate()
        .skip(usize::from(latest))
        .take_while(|(i, _)| i % 128 != 0 || current())
        .filter_map(|(i, commit)| {
            let score = [&commit.subject, &commit.author, &commit.sha]
                .into_iter()
                .filter_map(|text| pattern.score(Utf32Str::new(text, &mut scratch), &mut matcher))
                .max()?;
            Some((Reverse((commit.sha.starts_with(query), score)), i))
        })
        .collect();
    if !current() {
        return Vec::new();
    }
    ranked.sort_unstable();
    latest
        .then_some(0)
        .into_iter()
        .chain(ranked.into_iter().map(|(_, i)| i))
        .collect()
}

#[cfg(test)]
pub fn ranked_files(files: &[File], shown: &[usize], query: &str) -> Vec<usize> {
    rank_paths(
        shown.iter().copied(),
        query,
        |i| {
            let f = &files[i];
            (
                f.path.as_path(),
                (f.status == 'R').then_some(f.before.as_path()),
            )
        },
        || true,
    )
}
fn rank_paths<'a>(
    shown: impl Iterator<Item = usize>,
    query: &str,
    paths: impl Fn(usize) -> (&'a Path, Option<&'a Path>),
    current: impl Fn() -> bool,
) -> Vec<usize> {
    if query.is_empty() {
        return shown.collect();
    }
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut scratch = Vec::new();
    let mut score = |path: &Path| {
        let full = path.to_string_lossy();
        let name = path.file_name()?.to_string_lossy();
        let whole = pattern.score(Utf32Str::new(&full, &mut scratch), &mut matcher)?;
        let basename = pattern.score(Utf32Str::new(&name, &mut scratch), &mut matcher);
        Some((
            name.eq_ignore_ascii_case(query),
            basename.is_some(),
            whole + basename.unwrap_or(0),
        ))
    };
    let mut hits: Vec<_> = shown
        .enumerate()
        .take_while(|(i, _)| i % 128 != 0 || current())
        .filter_map(|(_, i)| {
            let (path, before) = paths(i);
            let mut rank = score(path);
            if let Some(before) = before {
                rank = rank.max(score(before));
            }
            Some((Reverse(rank?), path, i))
        })
        .collect();
    if !current() {
        return Vec::new();
    }
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, id)| id).collect()
}
