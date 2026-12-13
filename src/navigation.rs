use crate::{
    git::{Branch, File, Review, RevisionPins},
    history::Commit,
};
use gpui::{FocusHandle, Pixels, ScrollStrategy, Size, px, size};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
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
    pub show_whitespace: bool,
    zoom: crate::zoom::Zoom,
    pub row_sizes: Rc<Vec<Size<Pixels>>>,
    pub matching_count: usize,
    contents: PreparedTree,
    toggled_folders: Arc<HashSet<PathBuf>>,
    initially_closed: bool,
    pending_reveal: std::cell::Cell<Option<usize>>,
}

impl FileTree {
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
    pub fn install(&mut self, contents: PreparedTree) {
        self.pending_reveal.set(None);
        self.initially_closed = true;
        self.matching_count = contents.matches.len();
        self.contents = contents;
        self.update_sizes();
    }
    fn flatten(&mut self) {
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
    Branch(RefSide),
    Commit(RefSide),
}

impl PickerKind {
    pub fn segment(self) -> Option<usize> {
        match self {
            Self::Files => None,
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
    pub index: usize,
    pub commit: &'a Commit,
    pub pinned_sha: Option<&'a str>,
}

pub struct FilePicker {
    pub edge: crate::motion::ScrollEdge,
    pub kind: PickerKind,
    pub commits: Arc<[Commit]>,
    pub default_results: Arc<[usize]>,
    pub branch_tip: Option<Commit>,
    pub loading_history: bool,
    pub history_message: Option<String>,
    pub counts: Rc<HashMap<usize, Option<(usize, usize)>>>,
    pub loading_counts: bool,
    pub results: Arc<[usize]>,
    pub selected: usize,
    pub return_focus: Option<FocusHandle>,
    pub scroll: gpui::UniformListScrollHandle,
}

impl FilePicker {
    pub fn new(return_focus: Option<FocusHandle>) -> Self {
        Self {
            kind: PickerKind::Files,
            commits: Default::default(),
            default_results: Default::default(),
            branch_tip: None,
            loading_history: false,
            history_message: None,
            counts: Default::default(),
            loading_counts: false,
            results: Default::default(),
            selected: 0,
            edge: Default::default(),
            return_focus,
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }
    pub fn search(&mut self, files: &[File], shown: &[usize], query: &str) {
        self.set_results(ranked_files(files, shown, query.trim()));
    }
    pub fn search_branches(&mut self, refs: &[Branch], query: &str) {
        let query = query.trim();
        if query.is_empty() {
            self.set_results((0..refs.len()).collect());
            return;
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
        let matches = refs
            .iter()
            .enumerate()
            .filter_map(|(i, branch)| {
                pattern
                    .score(Utf32Str::new(&branch.name, &mut scratch), &mut matcher)
                    .map(|_| i)
            })
            .collect();
        self.set_results(matches);
    }
    // Commit IDs are their history indices. The extra Latest row follows the tip on refresh.
    pub fn commit_choice(&self, id: usize) -> CommitChoice<'_> {
        let latest = id == self.commits.len();
        let index = if latest { 0 } else { id };
        let commit = if latest {
            self.branch_tip.as_ref().expect("Latest has a resolved tip")
        } else {
            &self.commits[index]
        };
        CommitChoice {
            index,
            commit,
            pinned_sha: (!latest).then_some(commit.sha.as_str()),
        }
    }

    pub fn search_commits(&mut self, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            self.reset_results(self.default_results.clone());
            return;
        }
        let pattern = Pattern::new(
            query,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut scratch = Vec::new();
        let mut ranked: Vec<_> = self
            .commits
            .iter()
            .enumerate()
            .filter_map(|(i, commit)| {
                let score = [&commit.subject, &commit.author, &commit.sha]
                    .into_iter()
                    .filter_map(|text| {
                        pattern.score(Utf32Str::new(text, &mut scratch), &mut matcher)
                    })
                    .max()?;
                Some((Reverse((commit.sha.starts_with(query), score)), i))
            })
            .collect();
        ranked.sort_unstable();
        let latest = self.branch_tip.is_some() && "latest".starts_with(&query.to_lowercase());
        self.set_results(
            latest
                .then_some(self.commits.len())
                .into_iter()
                .chain(ranked.into_iter().map(|(_, i)| i))
                .collect(),
        );
    }

    pub fn search_snapshot(
        &mut self,
        entries: &[crate::snapshot::Entry],
        shown: &[usize],
        query: &str,
    ) {
        self.set_results(rank_paths(shown, query.trim(), |i| {
            (&entries[i].path, None)
        }));
    }
    fn set_results(&mut self, results: Vec<usize>) {
        self.reset_results(results.into());
    }
    fn reset_results(&mut self, results: Arc<[usize]>) {
        self.results = results;
        self.selected = 0;
        self.scroll_handle().set_offset(Default::default());
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn scroll_handle(&self) -> gpui::ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    // Keep the same logical top row as the picker scales, including a
    // previously pinned commit far down the list. New queries reset to zero.
    pub fn scroll_for_height(&self, row_height: Pixels) -> gpui::UniformListScrollHandle {
        let state = self.scroll.0.borrow();
        let height = row_height * self.results.len();
        if let Some(last) = state.last_item_size
            && last.contents.height > px(0.)
            && last.contents.height != height
        {
            let offset = state.base_handle.offset();
            state.base_handle.set_offset(gpui::point(
                offset.x,
                offset.y * (height / last.contents.height),
            ));
        }
        self.scroll.clone()
    }

    pub fn step(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.results.len().saturating_sub(1));
        if !self.results.is_empty() {
            let edge = if delta < 0 {
                ScrollStrategy::Top
            } else {
                ScrollStrategy::Bottom
            };
            self.scroll.scroll_to_item(self.selected, edge);
        }
    }
}

pub fn ranked_files(files: &[File], shown: &[usize], query: &str) -> Vec<usize> {
    rank_paths(shown, query, |i| {
        let f = &files[i];
        (
            f.path.as_path(),
            (f.status == 'R').then_some(f.before.as_path()),
        )
    })
}
fn rank_paths<'a>(
    shown: &[usize],
    query: &str,
    paths: impl Fn(usize) -> (&'a Path, Option<&'a Path>),
) -> Vec<usize> {
    if query.is_empty() {
        return shown.to_vec();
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
        .iter()
        .filter_map(|&i| {
            let (path, before) = paths(i);
            let mut rank = score(path);
            if let Some(before) = before {
                rank = rank.max(score(before));
            }
            Some((Reverse(rank?), path, i))
        })
        .collect();
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, id)| id).collect()
}
