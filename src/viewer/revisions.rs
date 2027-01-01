use super::*;
use crate::{
    history,
    navigation::{BranchDiscovery, WorktreeRow},
    operation::Operation,
    worktrees::Checkout,
};
use std::ops::Range;

#[derive(Clone, PartialEq, Eq, Hash)]
struct HistoryKey {
    repo: PathBuf,
    branch: String,
    tip: String,
    include: Option<String>,
    default: Option<git::DefaultBranch>,
}

impl HistoryKey {
    fn new(view: &Viewer, side: RefSide) -> Self {
        let review = &view.review;
        let branch = side.name(review);
        if let Some(head) = side.remote_head(review) {
            let selected = side.pin(view.display_pins());
            let tip = head
                .tip
                .as_deref()
                .or(selected)
                .expect("remote tip or snapshot");
            return Self {
                repo: review.root.clone(),
                branch: branch.into(),
                tip: tip.into(),
                include: selected.filter(|sha| *sha != tip).map(str::to_owned),
                default: review.remote.default.clone(),
            };
        }
        let selected = side
            .pin(view.display_pins())
            .filter(|sha| !matches!(*sha, git::WORKTREE | git::AUTO));
        let tip = git::Branch::find(&review.refs, branch)
            .map(|r| r.tip.as_str())
            .or(selected)
            .unwrap_or(branch);
        Self {
            repo: review.root.clone(),
            branch: branch.into(),
            tip: tip.into(),
            include: selected.filter(|sha| *sha != tip).map(str::to_owned),
            default: review.default_branch.clone(),
        }
    }
    fn prepare(&self) -> anyhow::Result<PreparedHistory> {
        let history =
            history::history_at(&self.repo, &self.branch, &self.tip, self.default.as_ref())?;
        // A nonempty topo-ordered log already starts with the tip. A merged
        // branch or an unknown default branch still needs a pinnable tip.
        let mut commits = history.commits;
        if commits.is_empty() {
            commits.push(history.tip);
        }
        // A force-push or the default-branch exclusion can hide the reviewed commit.
        if let Some(sha) = &self.include
            && !commits.iter().any(|commit| commit.sha == *sha)
        {
            commits.insert(1, history::read_commit(&self.repo, sha)?);
        }
        Ok(PreparedHistory {
            commits: commits.into(),
            notice: history.notice,
        })
    }
}

struct PreparedHistory {
    commits: Arc<[history::Commit]>,
    notice: Option<String>,
}

struct CachedHistory {
    history: PreparedHistory,
    counts: Rc<HashMap<usize, Option<(usize, usize)>>>,
    loading_counts: bool,
    last_worktree: Option<WorktreeCounts>,
}

struct WorktreeCounts {
    checkout: PathBuf,
    lines: (usize, usize),
}

impl CachedHistory {
    fn apply(
        &self,
        picker: &mut FilePicker,
        query: &str,
        review: &Review,
        session: Option<&ReviewSession>,
        side: RefSide,
    ) {
        let pins = session.map_or(&review.pins, |s| &s.display_pins);
        picker.loading_history = false;
        picker.commits = self.history.commits.clone();
        let checkout = match side {
            RefSide::Source => &review.source_checkout,
            RefSide::Target => &review.target_checkout,
        };
        picker.history_message = self.history.notice.clone();
        picker.worktree = match checkout {
            Checkout::Available(tree) if side.remote_head(review).is_none() => {
                // Linked checkouts can share a branch tip but have different edits.
                let cached = self
                    .last_worktree
                    .as_ref()
                    .filter(|last| last.checkout == tree.path)
                    .map(|last| last.lines);
                Some(WorktreeRow::Pending {
                    checkout: tree.path.clone(),
                    cached,
                })
            }
            Checkout::Ambiguous => {
                picker.history_message = Some(
                    "This branch has multiple worktrees. Open the intended checkout to review local edits.".into(),
                );
                None
            }
            _ => None,
        };
        picker.prepare_commit_rows(review, pins, side);
        picker.counts.clone_from(&self.counts);
        picker.loading_counts = self.loading_counts;
        if query.trim().is_empty() {
            picker.show_all();
        }
    }
}

#[derive(Default)]
pub(super) struct Histories {
    generation: usize,
    pending: HashSet<HistoryKey>,
    ready: std::collections::VecDeque<(HistoryKey, CachedHistory)>,
}

impl Histories {
    fn get(&mut self, key: &HistoryKey) -> Option<&mut CachedHistory> {
        // A pinned commit may already be in the ordinary branch history.
        // Keep its existing counts and scroll indices in that case.
        let index = self.ready.iter().position(|(k, cached)| {
            k == key
                || (k.include.is_none()
                    && k.repo == key.repo
                    && k.branch == key.branch
                    && k.tip == key.tip
                    && k.default == key.default
                    && key
                        .include
                        .as_ref()
                        .is_some_and(|sha| cached.history.commits.iter().any(|c| c.sha == *sha)))
        })?;
        if index != 0 {
            let entry = self.ready.remove(index)?;
            self.ready.push_front(entry);
        }
        Some(&mut self.ready[0].1)
    }
}

const BRANCH_TTL: Duration = Duration::from_secs(5 * 60);
const BRANCH_RETRY: Duration = Duration::from_secs(30);
const TIP_TTL: Duration = Duration::from_secs(60 * 60);

type RecentTips = Arc<HashMap<String, (Instant, git::VerifiedTip)>>;

pub(super) struct FetchedTips {
    pub tips: Vec<git::VerifiedTip>,
    pub at: Instant,
}

pub(super) struct LatestRefs {
    refs: Arc<[git::Branch]>,
    tips: RecentTips,
}

#[derive(Default)]
pub(super) struct BranchCache {
    root: PathBuf,
    tips: RecentTips,
    snapshot: Option<BranchSnapshot>,
    order: Arc<[usize]>,
    last_selected: [Option<usize>; 2],
    next_check: Option<Instant>,
    warning: Option<String>,
    pending: Option<Arc<()>>,
}

struct BranchSnapshot {
    heads: Arc<[git::Branch]>,
    refs: Arc<[git::Branch]>,
    merged: Arc<[git::Branch]>,
}

impl ComparisonRequest {
    fn tracking<'a>(&'a self, refs: &'a LatestRefs, side: RefSide) -> Option<git::TrackingRef<'a>> {
        let (name, head) = match side {
            RefSide::Source => (&self.source, &self.remote.source),
            RefSide::Target => (&self.target, &self.remote.target),
        };
        if side.pin(&self.pins).is_some() || head.is_some() {
            return None;
        }
        if let Some((selected, branch)) = &self.fetch
            && *selected == side
        {
            return Some(git::TrackingRef::Discovered(branch));
        }
        let tracking = git::Branch::tracking_ref(&refs.refs, name)?;
        if let LoadTrigger::Picker(PickerKind::Branch(selected) | PickerKind::Commit(selected)) =
            self.trigger
            && selected != side
            && !(self.pins.automatic()
                && matches!(self.trigger, LoadTrigger::Picker(PickerKind::Branch(_))))
            && let git::TrackingRef::Existing(full) = tracking
            && let Some((_, tip)) = refs.tips.get(full)
        {
            return Some(git::TrackingRef::Cached(tip));
        }
        Some(tracking)
    }

    pub(super) fn refresh_latest(
        &mut self,
        op: &Operation,
        root: &std::path::Path,
        refs: &LatestRefs,
    ) -> anyhow::Result<Vec<git::VerifiedTip>> {
        let latest = [RefSide::Source, RefSide::Target]
            .into_iter()
            .filter_map(|side| self.tracking(refs, side));
        let fetched = op.fetch_latest(root, latest)?;
        if let Some((side, branch)) = &self.fetch {
            let name = branch.short_name(op, root)?;
            match side {
                RefSide::Source => self.source = name,
                RefSide::Target => self.target = name,
            }
        }
        self.remote.refresh(op, root);
        Ok(fetched)
    }
}

impl BranchSnapshot {
    fn new(heads: Arc<[git::Branch]>, refs: Arc<[git::Branch]>) -> Self {
        let merged = git::merge_branches(&refs, &heads);
        Self {
            heads,
            refs,
            merged,
        }
    }

    fn branches(&mut self, refs: &Arc<[git::Branch]>) -> Arc<[git::Branch]> {
        // A comparison may have fetched a previously untracked branch.
        if !Arc::ptr_eq(&self.refs, refs) {
            self.merged = git::merge_branches(refs, &self.heads);
            self.refs = refs.clone();
        }
        self.merged.clone()
    }
}

impl BranchCache {
    pub(super) fn set_repo(&mut self, root: &std::path::Path) {
        if self.root != root {
            *self = Self {
                root: root.to_owned(),
                ..Default::default()
            };
        }
    }

    pub(super) fn latest_refs(&mut self, review: &Review, now: Instant) -> LatestRefs {
        Arc::make_mut(&mut self.tips).retain(|_, (expires, _)| now < *expires);
        LatestRefs {
            refs: review.refs.clone(),
            tips: self.tips.clone(),
        }
    }

    pub(super) fn record_fetch(&mut self, fetched: FetchedTips) {
        // Reusing a tip must not extend its lifetime.
        for tip in fetched.tips {
            Arc::make_mut(&mut self.tips)
                .insert(tip.destination.clone(), (fetched.at + TIP_TTL, tip));
        }
    }

    pub(super) fn invalidate(&mut self) {
        // Retain the previous heads as a fallback if a remote is offline.
        self.next_check = None;
        self.pending = None;
    }

    fn prepare_branches(&mut self, picker: &mut FilePicker, review: &Review) -> Arc<[git::Branch]> {
        let PickerKind::Branch(side) = picker.kind else {
            unreachable!()
        };
        let branches = self.snapshot.as_mut().map_or_else(
            || review.refs.clone(),
            |snapshot| snapshot.branches(&review.refs),
        );
        if self.order.len() != branches.len() {
            self.order = (0..branches.len()).collect();
        }
        let index = &mut self.last_selected[side as usize];
        let matches = side.branch_matcher(review);
        // Verify the saved index against the current ref even when the listing was reordered.
        if !index.and_then(|i| branches.get(i)).is_some_and(&matches) {
            *index = branches.iter().position(matches);
        }
        picker.current_revision = *index;
        picker.default_results = self.order.clone();
        branches
    }

    fn complete(&mut self, result: anyhow::Result<(BranchSnapshot, Vec<String>)>, now: Instant) {
        self.pending = None;
        self.warning = match result {
            Ok((snapshot, failed)) => {
                self.snapshot = Some(snapshot);
                (!failed.is_empty()).then(|| format!("Could not check {}", failed.join(", ")))
            }
            Err(_) => Some("Could not list Git remotes.".into()),
        };
        self.next_check = Some(
            now + if self.warning.is_some() {
                BRANCH_RETRY
            } else {
                BRANCH_TTL
            },
        );
    }
}

impl Viewer {
    pub fn pick_revision(&mut self, kind: PickerKind, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_diff_menu(w, cx);
        let Some(segment) = kind.segment() else {
            return;
        };
        if self.review_busy() || self.pending.is_some() {
            return;
        }
        let closing = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.kind == kind);
        self.dismiss_picker(w, cx);
        if closing {
            return;
        }
        self.commit_swatches();
        let mut picker = self.new_picker(Some(self.segment_focus[segment].clone()));
        picker.kind = kind;
        let field = match kind {
            PickerKind::Branch(_) => {
                self.open_branches(&mut picker, cx);
                &self.ui.branches
            }
            PickerKind::Commit(side) => {
                let key = HistoryKey::new(self, side);
                if let Some(cached) = self.histories.get(&key) {
                    cached.apply(&mut picker, "", &self.review, self.session.as_ref(), side);
                } else {
                    picker.loading_history = true;
                    self.load_history(key, cx);
                }
                &self.ui.commits
            }
            PickerKind::Files | PickerKind::External => unreachable!(),
        };
        self.picker = Some(picker);
        self.segment_motion[segment].set(true);
        let field = field.clone();
        self.set_field(field.clone(), "", w, cx);
        field.update(cx, |s, cx| {
            s.focus(w, cx);
        });
        cx.notify();
    }

    fn open_branches(&mut self, picker: &mut FilePicker, cx: &mut Context<Self>) {
        let cache = &mut self.branch_cache;
        cache.set_repo(&self.state.repo);
        picker.branches = cache.prepare_branches(picker, &self.review);
        picker.branch_warning = cache.warning.clone();
        picker.show_all();
        if cache
            .next_check
            .is_some_and(|next| cx.background_executor().now() < next)
        {
            return;
        }
        picker.discovering = Some(if cache.snapshot.is_none() {
            BranchDiscovery::Loading
        } else {
            BranchDiscovery::Refreshing
        });
        if cache.pending.is_some() {
            return;
        }
        let token = Arc::downgrade(cache.pending.insert(Arc::new(())));
        let root = cache.root.clone();
        let refs = self.review.refs.clone();
        let previous = cache
            .snapshot
            .as_ref()
            .map(|s| s.heads.clone())
            .unwrap_or_default();
        #[cfg(test)]
        let gate = self.discovery_gate.take();
        let active = token.clone();
        let work = cx.background_spawn(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            anyhow::ensure!(active.strong_count() > 0, "Branch discovery cancelled");
            let discovery = git::discover_branches(&root, &previous)?;
            Ok((
                BranchSnapshot::new(discovery.heads, refs),
                discovery.failed,
                discovery.verified,
            ))
        });
        cx.spawn(async move |this, cx| {
            let discovered = work.await;
            let _ = this.update(cx, |v, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                let discovered = discovered.map(|(snapshot, failed, verified)| {
                    v.storage.discovery(v.branch_cache.root.clone(), verified);
                    (snapshot, failed)
                });
                v.branch_cache
                    .complete(discovered, cx.background_executor().now());
                v.accept_discovery(cx);
            });
        })
        .detach();
    }

    fn accept_discovery(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut().filter(|p| p.discovering.is_some()) else {
            return;
        };
        picker.discovering = None;
        picker.branch_warning = self.branch_cache.warning.clone();
        let waiting = picker.awaiting_current_branch();
        let branches = self.branch_cache.prepare_branches(picker, &self.review);
        cx.notify();
        let query = self.ui.branches.read(cx).value();
        if query.trim().is_empty() {
            if waiting {
                picker.branches = branches;
                picker.show_all();
            } else {
                picker.apply_branch_results(branches, picker.default_results.clone());
            }
            return;
        }
        picker.incoming_branches = Some(branches);
        let previous = picker.pending.take();
        self.match_picker(&query, cx);
        if let Some(pending) = self.picker.as_mut().and_then(|p| p.pending.as_mut()) {
            if let Some(previous) = previous {
                pending.steps = previous.steps;
                pending.enter = previous.enter;
            } else {
                pending.preserve_page = true;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn prepared_histories(&self) -> usize {
        self.histories.ready.len()
    }

    pub(super) fn schedule_histories(&mut self, cx: &mut Context<Self>) {
        self.histories.generation += 1;
        let generation = self.histories.generation;
        let keys = [RefSide::Source, RefSide::Target].map(|side| HistoryKey::new(self, side));
        self.histories.ready.retain(|(k, _)| {
            keys.contains(k)
                || (k.include.is_none()
                    && k.repo == self.review.root
                    && k.default == self.review.default_branch
                    && self
                        .review
                        .refs
                        .iter()
                        .any(|r| r.name == k.branch && r.tip == k.tip))
        });
        let delay = cx.background_executor().timer(Duration::from_millis(200));
        cx.spawn(async move |this, cx| {
            delay.await;
            let _ = this.update(cx, |v, cx| {
                if generation == v.histories.generation {
                    for key in keys {
                        v.load_history(key, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn active_history(&self, key: &HistoryKey) -> Option<RefSide> {
        let PickerKind::Commit(side) = self.picker.as_ref()?.kind else {
            return None;
        };
        (HistoryKey::new(self, side) == *key).then_some(side)
    }

    fn load_history(&mut self, key: HistoryKey, cx: &mut Context<Self>) {
        if self.histories.get(&key).is_some() || !self.histories.pending.insert(key.clone()) {
            return;
        }
        let request = key.clone();
        let work = cx
            .background_executor()
            .spawn(async move { request.prepare() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |v, cx| {
                v.histories.pending.remove(&key);
                if ![RefSide::Source, RefSide::Target]
                    .iter()
                    .any(|&s| HistoryKey::new(v, s) == key)
                {
                    return;
                }
                let side = v.active_history(&key);
                match result {
                    Ok(history) => {
                        let cached = CachedHistory {
                            history,
                            counts: Default::default(),
                            loading_counts: false,
                            last_worktree: None,
                        };
                        if let Some(side) = side
                            && let Some(picker) = &mut v.picker
                        {
                            let query = v.ui.commits.read(cx).value();
                            cached.apply(picker, &query, &v.review, v.session.as_ref(), side);
                            if !query.is_empty() {
                                v.match_picker(&query, cx);
                            }
                        }
                        v.histories.ready.push_front((key, cached));
                        v.histories.ready.truncate(4);
                    }
                    Err(e) => {
                        if side.is_some()
                            && let Some(picker) = &mut v.picker
                        {
                            picker.loading_history = false;
                            picker.history_message = Some(format!("Could not load history: {e}"));
                        }
                    }
                }
                if side.is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_worktree_counts(row: &mut WorktreeRow, branch: &str, cx: &mut Context<Self>) {
        let WorktreeRow::Pending { checkout, cached } = row else {
            return;
        };
        let checkout = checkout.clone();
        let branch = branch.to_owned();
        let owner = Arc::new(());
        let token = Arc::downgrade(&owner);
        let op = Operation::new(token.clone(), Duration::from_secs(30));
        *row = WorktreeRow::Loading {
            owner,
            cached: *cached,
        };
        let task = cx.background_spawn(async move {
            let lines = history::worktree_line_counts(&op, &checkout, &branch).ok()?;
            Some(WorktreeCounts { checkout, lines })
        });
        cx.spawn(async move |this, cx| {
            let counts = task.await;
            let _ = this.update(cx, |v, cx| {
                if let Some(picker) = &mut v.picker
                    && let PickerKind::Commit(side) = picker.kind
                    && let Some(WorktreeRow::Loading { owner, .. }) = &picker.worktree
                    && token.ptr_eq(&Arc::downgrade(owner))
                {
                    picker.worktree = Some(WorktreeRow::Ready(counts.as_ref().map(|c| c.lines)));
                    if let Some(counts) = counts
                        && let Some(cached) = v.histories.get(&HistoryKey::new(v, side))
                    {
                        cached.last_worktree = Some(counts);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_visible_counts(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let PickerKind::Commit(side) = picker.kind else {
            return;
        };
        let Some(visible) = picker.results.get(range) else {
            return;
        };
        if let Some(id) = picker.worktree_row()
            && visible.contains(&id)
            && let Some(row) = &mut picker.worktree
        {
            Self::load_worktree_counts(row, side.name(&self.review), cx);
        }
        if picker.loading_counts {
            return;
        }
        let workset: Vec<_> = visible
            .iter()
            .filter(|id| !picker.counts.contains_key(id))
            .filter_map(|&id| Some((id, picker.commits.get(id)?.clone())))
            .collect();
        if workset.is_empty() {
            return;
        }
        picker.loading_counts = true;
        let key = HistoryKey::new(self, side);
        if let Some(cached) = self.histories.get(&key) {
            cached.loading_counts = true;
        }
        let root = self.review.root.clone();
        let counts = cx.background_executor().spawn(async move {
            workset
                .into_iter()
                .map(|(i, c)| (i, history::line_counts(&root, &c).ok()))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let counts = counts.await;
            let _ = this.update(cx, |v, cx| {
                let visible = v.active_history(&key).is_some();
                let Some(cached) = v.histories.get(&key) else {
                    return;
                };
                cached.loading_counts = false;
                if visible && let Some(picker) = &mut v.picker {
                    picker.counts = Default::default();
                }
                Rc::make_mut(&mut cached.counts).extend(counts);
                if visible && let Some(picker) = &mut v.picker {
                    picker.loading_counts = false;
                    picker.counts = cached.counts.clone();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn choose_result(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        if picker.disabled(id) {
            return;
        }
        let mut fetch = None;
        let mut pins = self.display_pins().clone();
        let mut remote = self.review.remote.clone();
        let (mut source, mut target) = (self.review.source.clone(), self.review.target.clone());
        let kind = picker.kind;
        match kind {
            PickerKind::External => {
                self.submit_review(Some(id), cx);
                return;
            }
            PickerKind::Files => {
                let available = if self.files.enabled {
                    self.sidebar_snapshot().entries().get(id).is_some()
                } else {
                    self.tree_review().files.get(id).is_some()
                        && self.tree_files().binary_search(&id).is_ok()
                };
                if available {
                    self.choose_file(id, w, cx);
                }
                return;
            }
            PickerKind::Branch(side) => {
                let Some(selected) = picker.branches.get(id) else {
                    return;
                };
                let same_remote = side.remote_head(&self.review).is_some()
                    && side.is_current_branch(&self.review, selected);
                if !same_remote {
                    fetch = selected.fetch.clone().map(|remote| (side, remote));
                    let branch = selected.name.clone();
                    match side {
                        RefSide::Source => {
                            source = branch;
                            remote.source = None;
                        }
                        RefSide::Target => {
                            target = branch;
                            remote.target = None;
                        }
                    }
                }
                side.set_pin(&mut pins, None);
                let same =
                    remote.is_empty() && git::Branch::same_ref(&picker.branches, &source, &target);
                if same
                    && pins.source.as_deref() != Some(git::WORKTREE)
                    && (pins.target.is_none() || pins.target.as_ref() == Some(&selected.tip))
                {
                    // Selecting the source branch can also land on a pinned target.
                    pins.target = Some(git::AUTO.into());
                } else if !same && pins.automatic() {
                    pins.target = None;
                }
            }
            PickerKind::Commit(side) => {
                let pin = if picker.actions.latest == Some(id) {
                    if self.session.is_some() && side.pin(&pins).is_none() {
                        self.dismiss_picker(w, cx);
                        // Keep the MR's recorded comparison while rechecking both labels.
                        self.refresh(cx);
                        return;
                    }
                    None
                } else if picker.actions.auto == Some(id) {
                    Some(git::AUTO.into())
                } else if picker.worktree_row() == Some(id) {
                    Some(git::WORKTREE.into())
                } else if let Some(commit) = picker.commits.get(id) {
                    Some(commit.sha.clone())
                } else {
                    return;
                };
                if side == RefSide::Source && self.review.same_branch() && pins.follows_source() {
                    pins.target = (pin.as_deref() != Some(git::WORKTREE)).then(|| git::AUTO.into());
                }
                side.set_pin(&mut pins, pin);
            }
        }
        self.dismiss_picker(w, cx);
        self.reload_revisions(
            ComparisonRequest {
                source,
                target,
                pins,
                remote,
                trigger: LoadTrigger::Picker(kind),
                origin: ToastOrigin::UserAction,
                fetch,
            },
            cx,
        );
    }
}
