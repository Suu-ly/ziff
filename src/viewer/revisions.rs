use super::*;
use crate::history;
use std::ops::Range;

#[derive(Clone, PartialEq, Eq, Hash)]
struct HistoryKey {
    repo: PathBuf,
    branch: String,
    tip: String,
    default: Option<git::DefaultBranch>,
}

impl HistoryKey {
    fn new(review: &Review, side: RefSide) -> Self {
        let branch = side.name(review);
        let tip = review
            .refs
            .iter()
            .find(|r| r.name == branch)
            .map_or(branch, |r| r.tip.as_str());
        Self {
            repo: review.root.clone(),
            branch: branch.into(),
            tip: tip.into(),
            default: review.default_branch.clone(),
        }
    }
    fn prepare(&self) -> anyhow::Result<PreparedHistory> {
        let history =
            history::history_at(&self.repo, &self.branch, &self.tip, self.default.as_ref())?;
        // A nonempty topo-ordered log already starts with the tip. A merged
        // branch or an unknown default branch still needs a Latest row.
        let mut commits = history.commits;
        if commits.is_empty() {
            commits.push(history.tip);
        }
        Ok(PreparedHistory {
            order: (0..commits.len()).collect(),
            commits: commits.into(),
            notice: history.notice,
        })
    }
}

struct PreparedHistory {
    commits: Arc<[history::Commit]>,
    notice: Option<String>,
    order: Arc<[usize]>,
}

struct CachedHistory {
    history: PreparedHistory,
    counts: Rc<HashMap<usize, Option<(usize, usize)>>>,
    loading_counts: bool,
}

impl CachedHistory {
    fn apply(&self, picker: &mut FilePicker, query: &str, pin: Option<&str>) {
        picker.loading_history = false;
        picker.commits = self.history.commits.clone();
        picker.default_results = self.history.order.clone();
        picker.history_message = self.history.notice.clone();
        picker.counts.clone_from(&self.counts);
        picker.loading_counts = self.loading_counts;
        picker.show_all();
        if query.is_empty()
            && let Some(sha) = pin
            && let Some(i) = picker.commits.iter().position(|commit| commit.sha == sha)
        {
            picker.select_pinned_commit(i);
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
        let index = self.ready.iter().position(|(k, _)| k == key)?;
        if index != 0 {
            let entry = self.ready.remove(index)?;
            self.ready.push_front(entry);
        }
        Some(&mut self.ready[0].1)
    }
}

impl Viewer {
    pub fn pick_revision(&mut self, kind: PickerKind, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_diff_menu(w, cx);
        let Some(segment) = kind.segment() else {
            return;
        };
        if self.pending.is_some() {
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
        self.open_swatches = None;
        let mut picker = FilePicker::new(Some(self.segment_focus[segment].clone()));
        picker.kind = kind;
        let field = match kind {
            PickerKind::Branch(_) => {
                picker.branches = self.review.refs.clone();
                picker.search_branches("");
                self.discover_branches(&mut picker, cx);
                &self.ui.branches
            }
            PickerKind::Commit(side) => {
                let key = HistoryKey::new(&self.review, side);
                if let Some(cached) = self.histories.get(&key) {
                    cached.apply(&mut picker, "", side.pin(&self.review.pins));
                } else {
                    picker.loading_history = true;
                    self.load_history(key, cx);
                }
                &self.ui.commits
            }
            PickerKind::Files => unreachable!(),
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

    fn discover_branches(&mut self, picker: &mut FilePicker, cx: &mut Context<Self>) {
        let token = Arc::downgrade(picker.discovering.insert(Arc::new(())));
        let root = self.review.root.clone();
        let known = picker.branches.clone();
        #[cfg(test)]
        let gate = self.discovery_gate.take();
        let active = token.clone();
        let work = cx.background_spawn(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            anyhow::ensure!(active.strong_count() > 0, "Branch picker closed");
            git::discover_branches(&root, known)
        });
        cx.spawn(async move |this, cx| {
            let discovered = work.await;
            let _ = this.update(cx, |v, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                v.accept_discovery(discovered, cx);
            });
        })
        .detach();
    }

    fn accept_discovery(
        &mut self,
        discovered: anyhow::Result<git::Discovery>,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        picker.discovering = None;
        cx.notify();
        let has_new_branches = match discovered {
            Ok(discovery) => {
                if !discovery.failed.is_empty() {
                    picker.branch_warning =
                        Some(format!("Could not check {}", discovery.failed.join(", ")));
                }
                let added = discovery.branches.len() > picker.branches.len();
                picker.branches = discovery.branches;
                added
            }
            Err(_) => {
                picker.branch_warning = Some("Could not list Git remotes.".into());
                false
            }
        };
        // If matching already finished with no local candidates, run
        // the final query once and consume any queued navigation.
        if !has_new_branches && (!picker.results.is_empty() || picker.pending.is_none()) {
            return;
        }
        let query = self.ui.branches.read(cx).value();
        if query.trim().is_empty() {
            picker.results = (0..picker.branches.len()).collect();
            return;
        }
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
        let keys =
            [RefSide::Source, RefSide::Target].map(|side| HistoryKey::new(&self.review, side));
        self.histories.ready.retain(|(k, _)| {
            k.repo == self.review.root
                && k.default == self.review.default_branch
                && self
                    .review
                    .refs
                    .iter()
                    .any(|r| r.name == k.branch && r.tip == k.tip)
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
        (HistoryKey::new(&self.review, side) == *key).then_some(side)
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
                    .any(|&s| HistoryKey::new(&v.review, s) == key)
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
                        };
                        if let Some(side) = side
                            && let Some(picker) = &mut v.picker
                        {
                            let query = v.ui.commits.read(cx).value();
                            cached.apply(picker, &query, side.pin(&v.review.pins));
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

    pub fn load_visible_counts(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let PickerKind::Commit(side) = picker.kind else {
            return;
        };
        if picker.loading_counts {
            return;
        }
        let workset: Vec<_> = picker.results[range]
            .iter()
            .filter(|id| !picker.counts.contains_key(id))
            .map(|&id| (id, picker.commits[id].clone()))
            .collect();
        if workset.is_empty() {
            return;
        }
        picker.loading_counts = true;
        let key = HistoryKey::new(&self.review, side);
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
        let mut fetch = None;
        let mut pins = self.review.pins.clone();
        let (mut source, mut target) = (self.review.source.clone(), self.review.target.clone());
        let kind = picker.kind;
        match kind {
            PickerKind::Files => {
                self.choose_file(id, w, cx);
                return;
            }
            PickerKind::Branch(side) => {
                let selected = &picker.branches[id];
                fetch = selected.fetch.clone().map(|remote| (side, remote));
                let branch = selected.name.clone();
                match side {
                    RefSide::Source => source = branch,
                    RefSide::Target => target = branch,
                }
                side.set_pin(&mut pins, None);
            }
            PickerKind::Commit(side) => {
                side.set_pin(
                    &mut pins,
                    picker.commit_choice(id).pinned_sha.map(str::to_owned),
                );
            }
        }
        self.dismiss_picker(w, cx);
        self.reload_revisions(
            ComparisonRequest {
                source,
                target,
                pins,
                trigger: LoadTrigger::Picker(kind),
                fetch,
            },
            cx,
        );
    }
}
