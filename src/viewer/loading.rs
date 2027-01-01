use super::*;
use crate::navigation::ReviewPaths;
use crate::store::Totals;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewCounts {
    pub all: Totals,
    pub filtered: Totals,
    pub group: Option<Totals>,
}

impl ReviewCounts {
    pub fn current(self) -> Totals {
        self.group.unwrap_or(self.filtered)
    }
}

#[derive(Default)]
pub(super) struct FilteredFiles {
    pub shown: Vec<usize>,
    pub hidden_indentation: bool,
    pub counts: ReviewCounts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeStage {
    GitStats,
    WhitespaceAnalyzed,
}

/// The tree can be used before the patch and search index are installed. Keep its
/// indices and scroll handle separate from the previous, still recoverable review.
pub(crate) struct IncomingTree {
    pub review: Review,
    pub snapshot: Option<Box<crate::snapshot::Workspace>>,
    pub tree: FileTree,
    pub scroll: VirtualListScrollHandle,
    pub selected: Option<usize>,
    pub(super) open_in_files: Option<FileDestination>,
    pub hidden_indentation: bool,
    counts: ReviewCounts,
    pub paths: ReviewPaths,
    stage: TreeStage,
    group_filter: groups::GroupFilter,
    checked: HashSet<usize>,
}

pub(super) fn review_paths(review: &Review) -> ReviewPaths {
    review
        .files
        .iter()
        .map(|f| (f.path.clone(), (f.status == 'R').then(|| f.before.clone())))
        .collect()
}

pub(super) fn filtered_files(
    review: &Review,
    reviewed: &HashSet<usize>,
    state: &State,
    filter: &Filter,
    group: &groups::GroupFilter,
) -> FilteredFiles {
    let mut result = FilteredFiles::default();
    result.counts.group = group.grouped.then(Totals::default);
    for (i, file) in review.files.iter().enumerate() {
        result.counts.all.record(file.counts(true));
        if !filter.accepts(&file.path) || (!state.show_reviewed && reviewed.contains(&i)) {
            continue;
        }
        let in_group = group.includes(i);
        if !state.show_whitespace {
            result.hidden_indentation |=
                in_group && file.compact.as_ref().is_some_and(|d| d.hides_indentation);
            if !file.visible_without_whitespace() {
                continue;
            }
        }
        let changes = file.counts(state.show_whitespace);
        result.counts.filtered.record(changes);
        if in_group {
            result.shown.push(i);
            if let Some(counts) = &mut result.counts.group {
                counts.record(changes);
            }
        }
    }
    result
}

impl IncomingTree {
    fn ready(&self, state: &State) -> bool {
        self.stage == TreeStage::WhitespaceAnalyzed || state.show_whitespace
    }

    fn refilter(&mut self, state: &State, filter: &Filter) {
        if !self.ready(state) {
            // Hiding whitespace after publication needs patch data. Keep the
            // pending revision and folder state, but withdraw unverified rows.
            self.tree.update(&self.review.files, &[], None);
            return;
        }
        let result = filtered_files(
            &self.review,
            &self.checked,
            state,
            filter,
            &self.group_filter,
        );
        let shown = result.shown;
        self.hidden_indentation = result.hidden_indentation;
        self.counts = result.counts;
        self.selected = self.selected.filter(|i| shown.binary_search(i).is_ok());
        self.tree.show_whitespace = state.show_whitespace;
        self.tree.set_zoom(state.zoom);
        self.tree.update(&self.review.files, &shown, None);
    }
}

impl Viewer {
    pub(crate) fn header_counts(&self) -> Option<ReviewCounts> {
        let switching = self.is_loading(LoadTrigger::Repository);
        if self.files.enabled && !switching {
            return Some(self.counts);
        }
        if !self.tree_ready() && (switching || self.startup_elapsed().is_some()) {
            return None;
        }
        Some(
            self.incoming
                .as_ref()
                .map_or(self.counts, |next| next.counts),
        )
    }

    pub(crate) fn tree_ready(&self) -> bool {
        self.incoming
            .as_ref()
            .is_some_and(|next| next.ready(&self.state))
    }

    pub(super) fn publish_tree(
        &mut self,
        review: Review,
        stage: TreeStage,
        cx: &mut Context<Self>,
    ) {
        // Always use the current valid preferences, including edits made during Git I/O.
        let Ok(filter) = Filter::new(&self.state) else {
            return;
        };
        // Picker loads leave the merge request, even for the same branch pair.
        let scope = crate::groups::Scope::for_review(&review, None);
        let preview = if self.groups.scope.as_ref() == Some(&scope) {
            None
        } else {
            self.storage.preview(&review)
        };
        let progress = preview.as_ref().unwrap_or(&self.state);
        let mut incoming = IncomingTree {
            checked: progress.reviewed.matching(&review),
            group_filter: self.groups.preview(progress, &review, &scope),
            paths: review_paths(&review),
            snapshot: None,
            tree: if self.same_branches(&review) {
                self.tree.with_folder_state()
            } else {
                FileTree::default()
            },
            review,
            scroll: VirtualListScrollHandle::new(),
            selected: None,
            open_in_files: None,
            hidden_indentation: false,
            counts: Default::default(),
            stage,
        };
        incoming.refilter(&self.state, &filter);
        if self.is_loading(LoadTrigger::Refresh) {
            incoming.scroll.set_offset(self.sidebar_scroll.offset());
        }
        if self.files.enabled
            && self.is_loading(LoadTrigger::Repository)
            && incoming.review.root != self.review.root
        {
            self.prepare_snapshot(&mut incoming, cx);
        }
        self.incoming = Some(incoming);
        if !self.files.enabled {
            self.invalidate_document();
            self.hover.reset();
            self.refresh_file_picker(cx);
        }
        cx.notify();
    }

    // File view needs the entire source tree, not the filtered set of changes.
    // Keep it detached so failure can restore the old tabs and scroll position.
    fn prepare_snapshot(&self, next: &mut IncomingTree, cx: &mut Context<Self>) {
        let revision = (
            next.review.source_root().to_owned(),
            next.review.head.clone(),
        );
        let mut snapshot = Box::new(self.files.next_repository());
        snapshot.begin_listing_in(&next.review.root, revision.clone());
        let request = snapshot.request_listing(&revision);
        next.snapshot = Some(snapshot);
        let generation = self.generation;
        let work = cx.background_spawn(async move { request.load() });
        cx.spawn(async move |view, cx| {
            let Ok(listing) = work.await else { return };
            let _ = view.update(cx, |v, cx| {
                if v.generation == generation
                    && let Some(files) = v.incoming.as_mut().and_then(|tree| tree.snapshot.as_mut())
                {
                    files.tree.set_zoom(v.state.zoom);
                    files.accept(listing);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn install_tree(&mut self, next: IncomingTree, cx: &mut Context<Self>) {
        // The snapshot and the patch share a generation and Git's exact file order.
        // Reuse the mounted tree and any in-flight picker rather than refiltering it.
        let ready = next.ready(&self.state);
        self.tree = next.tree;
        self.sidebar_scroll = next.scroll;
        self.review_paths = next.paths;
        if ready {
            self.shown = self.tree.matches().to_vec();
            self.hidden_indentation = next.hidden_indentation;
            self.counts = next.counts;
            self.display_filtered(FilterChange::NewComparison, cx);
        } else {
            self.refilter_for(FilterChange::NewComparison, cx);
        }
        if let Some(destination) = next.open_in_files {
            self.open_after_comparison(destination, cx);
        }
        cx.background_spawn(async move { drop(next.review) })
            .detach();
    }

    // Window-dependent navigation runs after the comparison and its scroll state are installed.
    fn open_after_comparison(&self, destination: FileDestination, cx: &mut Context<Self>) {
        let window = self.window;
        let generation = self.generation;
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, w, cx| {
                let _ = view.update(cx, |v, cx| {
                    if generation == v.generation && !v.files.enabled {
                        v.open_in_file_view(destination, w, cx);
                    }
                });
            });
        });
    }

    pub(super) fn filter_incoming(&mut self, filter: &Filter) {
        if let Some(incoming) = &mut self.incoming {
            incoming.refilter(&self.state, filter);
        }
    }

    pub(super) fn same_branches(&self, review: &Review) -> bool {
        (&review.root, &review.source, &review.target)
            == (&self.review.root, &self.review.source, &self.review.target)
    }

    pub(crate) fn tree_review(&self) -> &Review {
        self.incoming
            .as_ref()
            .map_or(&self.review, |next| &next.review)
    }

    pub(crate) fn tree_files(&self) -> &[usize] {
        self.incoming
            .as_ref()
            .map_or(&self.shown, |next| next.tree.matches())
    }

    pub(crate) fn select_tree_file(
        &mut self,
        file: usize,
        origin: SelectionOrigin,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = &mut self.incoming {
            if next.tree.matches().binary_search(&file).is_ok() {
                next.open_in_files = None;
                next.selected = Some(file);
                if origin == SelectionOrigin::Navigation {
                    next.tree.reveal(file, &next.review.files[file].path);
                } else {
                    next.tree.follow(None);
                }
                cx.notify();
            }
        } else {
            self.jump_from(file, None, origin, cx);
        }
    }
}
