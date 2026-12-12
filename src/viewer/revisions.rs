use super::*;
use crate::history;
use std::ops::Range;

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
        self.picker_generation += 1;
        let mut picker = FilePicker::new(Some(self.segment_focus[segment].clone()));
        picker.zoom = self.state.zoom;
        picker.kind = kind;
        let field = match kind {
            PickerKind::Branch(_) => {
                picker.search_branches(&self.review.refs, "");
                &self.ui.branches
            }
            PickerKind::Commit(side) => {
                picker.loading_history = true;
                self.load_history(side, cx);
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

    fn load_history(&mut self, side: RefSide, cx: &mut Context<Self>) {
        let root = self.review.root.clone();
        let branch = side.name(&self.review).to_owned();
        let generation = self.picker_generation;
        let default = self.review.default_branch.clone();
        let work = cx
            .background_executor()
            .spawn(async move { history::branch_history(&root, &branch, default.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |v, cx| {
                let Some(picker) = &mut v.picker else {
                    return;
                };
                if generation != v.picker_generation || picker.kind != PickerKind::Commit(side) {
                    return;
                }
                picker.loading_history = false;
                match result {
                    Ok(history) => {
                        picker.commits = history.commits;
                        picker.branch_tip = Some(history.tip);
                        picker.history_message = history.notice;
                        let query = v.ui.commits.read(cx).value();
                        picker.search_commits(&query);
                        if query.is_empty()
                            && let Some(sha) = side.pin(&v.review.pins)
                            && let Some(i) = picker
                                .results
                                .iter()
                                .position(|&id| picker.commit_choice(id).pinned_sha == Some(sha))
                        {
                            picker.selected = i;
                            picker.scroll.scroll_to_item(i, ScrollStrategy::Center);
                        }
                    }
                    Err(e) => picker.history_message = Some(format!("Could not load history: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_visible_counts(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let kind = picker.kind;
        if !matches!(kind, PickerKind::Commit(_)) || picker.loading_counts {
            return;
        }
        let mut requested = HashSet::new();
        let workset: Vec<_> = picker.results[range]
            .iter()
            .copied()
            .map(|id| picker.commit_choice(id))
            .filter(|choice| {
                !picker.counts.contains_key(&choice.index) && requested.insert(choice.index)
            })
            .map(|choice| (choice.index, choice.commit.clone()))
            .collect();
        if workset.is_empty() {
            return;
        }
        picker.loading_counts = true;
        let generation = self.picker_generation;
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
                if let Some(picker) = &mut v.picker
                    && generation == v.picker_generation
                    && picker.kind == kind
                {
                    picker.loading_counts = false;
                    picker.counts.extend(counts);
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
        let mut pins = self.review.pins.clone();
        let (mut source, mut target) = (self.review.source.clone(), self.review.target.clone());
        let kind = picker.kind;
        match kind {
            PickerKind::Files => {
                self.choose_file(id, w, cx);
                return;
            }
            PickerKind::Branch(side) => {
                let branch = self.review.refs[id].name.clone();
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
            },
            cx,
        );
    }
}
