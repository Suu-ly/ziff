use super::*;
use crate::integration::{
    self, Operation, Request, ReviewChoice, ReviewProvider, SessionChange, Target,
};
use anyhow::{Context as _, Result, ensure};

pub(super) const LOAD_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn link_error(integration: &Integration, input: &str) -> Option<String> {
    if input.trim().is_empty() {
        return None;
    }
    integration
        .provider
        .validate(input)
        .err()
        .map(str::to_owned)
}

pub(crate) enum Link {
    Input(String),
    Request(Target),
}

#[derive(Clone, Copy)]
pub(super) enum LoadReason {
    Open,
    Refresh(ToastOrigin),
    Agent,
}

impl LoadReason {
    fn origin(self) -> ToastOrigin {
        match self {
            Self::Open => ToastOrigin::UserAction,
            Self::Refresh(origin) => origin,
            Self::Agent => ToastOrigin::Background,
        }
    }
}

struct Load {
    link: Link,
    checkout: PathBuf,
    chosen: bool,
    reason: LoadReason,
    budget: Duration,
}

pub(super) struct Ready {
    session: ReviewSession,
    review: Review,
    index: Arc<Index>,
    notes: Vec<Note>,
    comments_missing: bool,
    mapped: Option<refresh::MappedRefresh>,
}

pub(super) enum Step {
    Choose(Vec<ReviewChoice>),
    Checkout(Target),
    Ready(Box<Ready>),
}

pub(super) fn prepare_agent_review(
    provider: &dyn ReviewProvider,
    op: &Operation,
    checkout: PathBuf,
    link: &str,
    selection: Option<&str>,
) -> Result<Step> {
    let link = if let Some(selected) = selection {
        let choices = provider.resolve(Request {
            operation: op,
            value: link,
        })?;
        let choice = choices
            .into_iter()
            .find(|c| choice_id(&c.target) == selected)
            .context("The selected merge request is unavailable for this link")?;
        Link::Request(choice.target)
    } else {
        Link::Input(link.to_owned())
    };
    Load {
        link,
        checkout,
        chosen: false,
        reason: LoadReason::Agent,
        budget: LOAD_TIMEOUT,
    }
    .prepare(provider, op, None)
}

pub(super) fn prepare_saved_review(
    provider: &dyn ReviewProvider,
    op: &Operation,
    checkout: PathBuf,
    target: Target,
) -> Result<Step> {
    Load {
        link: Link::Request(target),
        checkout,
        chosen: true,
        reason: LoadReason::Agent,
        budget: LOAD_TIMEOUT,
    }
    .prepare(provider, op, None)
}

pub(super) fn choice_id(target: &Target) -> String {
    format!("{}!{}", target.repo, target.number)
}

impl Load {
    fn prepare(
        self,
        provider: &dyn ReviewProvider,
        op: &Operation,
        position: Option<refresh::Refresh>,
    ) -> Result<Step> {
        let current = || op.current();
        ensure!(current(), "Cancelled");
        op.report("Resolving the review link…");
        let target = match self.link {
            Link::Request(target) => target,
            Link::Input(input) => {
                let mut choices = provider.resolve(Request {
                    operation: op,
                    value: &input,
                })?;
                if choices.len() > 1 {
                    return Ok(Step::Choose(choices));
                }
                choices.pop().context("No reviews found.")?.target
            }
        };
        op.report("Checking the local repository…");
        let Some(remote) = integration::matching_remote(op, &self.checkout, |url| {
            provider.matches_remote(&target, url)
        }) else {
            ensure!(
                !self.chosen,
                "The selected checkout does not match {}. Choose its local repository.",
                target.repo
            );
            return Ok(Step::Checkout(target));
        };
        ensure!(current(), "Cancelled");
        op.report("Loading the review…");
        let snapshot = provider.load(Request {
            operation: op,
            value: &target,
        })?;
        let (mut review, display_pins) = snapshot.compare(op, &self.checkout, &remote)?;
        op.report("Indexing changes…");
        let index = Index::prepare(&mut review.files, current)
            .ok_or_else(|| anyhow::anyhow!("Cancelled"))?;
        let notes = snapshot.notes(&review, provider.id(), &target, &provider.label(&target));
        let session = ReviewSession {
            provider: provider.id(),
            target,
            display_pins,
        };
        let mapped = position.map(|anchor| anchor.map(&review, &index, current));
        Ok(Step::Ready(Box::new(Ready {
            mapped,
            review,
            session,
            notes,
            index: Arc::new(index),
            comments_missing: snapshot.discussions.is_none(),
        })))
    }
}

impl Viewer {
    pub(crate) fn display_pins(&self) -> &git::RevisionPins {
        self.session
            .as_ref()
            .map_or(&self.review.pins, |s| &s.display_pins)
    }

    pub(crate) fn review_busy(&self) -> bool {
        self.review_load.is_some()
            && self
                .picker
                .as_ref()
                .is_some_and(|p| p.kind == PickerKind::External)
    }

    fn review_failed(&mut self, reason: LoadReason, message: String, cx: &mut Context<Self>) {
        if matches!(reason, LoadReason::Open)
            && let Some(picker) = &mut self.picker
        {
            picker.show_review_error(message);
            cx.notify();
        } else {
            self.warn_from(reason.origin(), message, cx);
        }
    }

    pub(crate) fn open_external(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.integration.is_none()
            || self.review_busy()
            || self.pending.is_some()
            || self.shortcut_panel.is_some()
        {
            return;
        }
        if self
            .picker
            .as_ref()
            .is_none_or(|p| p.kind != PickerKind::External)
        {
            self.cancel_definition();
            self.dismiss_diff_menu(w, cx);
            self.dismiss_picker(w, cx);
            self.commit_swatches();
            self.review_load = None;
            self.clear_progress();
            let mut picker = self.new_picker(w.focused(cx));
            picker.kind = PickerKind::External;
            self.picker = Some(picker);
            self.set_field(self.ui.quick.clone(), "", w, cx);
        }
        self.ui.quick.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }

    // An error from the server leaves a valid link available for retry.
    pub(crate) fn review_link(&self, choice: Option<usize>, cx: &App) -> Option<Link> {
        if self.review_load.is_some() {
            return None;
        }
        let picker = self
            .picker
            .as_ref()
            .filter(|p| p.kind == PickerKind::External)?;
        if picker.requests.is_empty() {
            if choice.is_some() {
                return None;
            }
            let input = self.ui.quick.read(cx).value();
            self.integration.as_ref()?.provider.validate(&input).ok()?;
            Some(Link::Input(input.to_string()))
        } else {
            picker
                .requests
                .get(choice.unwrap_or(picker.selected))
                .map(|choice| Link::Request(choice.target.clone()))
        }
    }

    pub(crate) fn submit_review(&mut self, choice: Option<usize>, cx: &mut Context<Self>) {
        self.submit_review_with_budget(choice, LOAD_TIMEOUT, cx);
    }

    pub(crate) fn submit_review_with_budget(
        &mut self,
        choice: Option<usize>,
        budget: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.review_link(choice, cx) else {
            return;
        };
        self.picker
            .as_mut()
            .expect("open review picker")
            .begin_review_submission(choice);
        self.load_external(
            Load {
                link,
                checkout: self.state.repo.clone(),
                chosen: false,
                reason: LoadReason::Open,
                budget,
            },
            cx,
        );
    }

    pub(super) fn refresh_external(
        &mut self,
        target: Target,
        origin: ToastOrigin,
        budget: Duration,
        cx: &mut Context<Self>,
    ) {
        self.load_external(
            Load {
                link: Link::Request(target),
                checkout: self.review.root.clone(),
                chosen: false,
                reason: LoadReason::Refresh(origin),
                budget,
            },
            cx,
        );
    }

    fn load_external(&mut self, load: Load, cx: &mut Context<Self>) {
        let token = Arc::downgrade(self.review_load.insert(Arc::new(())));
        let mut op = Operation::new(token.clone(), load.budget);
        let reason = load.reason;
        self.track_progress(&mut op, token.clone(), cx);
        op.report("Checking your account…");
        self.watch_external(op.clone(), token.clone(), reason, cx);
        let worker = op.clone();
        let window = self.window;
        let position =
            matches!(reason, LoadReason::Refresh(_)).then(|| refresh::Refresh::capture(self));
        let provider = self
            .integration
            .as_ref()
            .expect("active integration")
            .provider
            .clone();
        let task = cx.background_spawn(async move {
            let mut session = SessionChange::Existing;
            let result = (|| {
                ensure!(worker.current(), "Cancelled");
                session = provider.authenticate(&worker)?;
                load.prepare(provider.as_ref(), &worker, position)
            })();
            (session, result)
        });
        let loading = self.storage.loading();
        #[cfg(test)]
        let gate = self.comparison_gate.take();
        cx.spawn(async move |this, cx| {
            let _loading = loading;
            let (session, result) = task.await;
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            if token.strong_count() == 0 {
                return;
            }
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |v, cx| {
                    if token.strong_count() == 0 {
                        return;
                    }
                    v.review_load = None;
                    v.clear_progress();
                    if session == SessionChange::SignedIn
                        && let Some(i) = &v.integration
                    {
                        i.ui.signed_in(cx);
                    }
                    let remaining = op.remaining();
                    if remaining.is_zero() {
                        v.review_failed(reason, op.timeout_message().into(), cx);
                        return;
                    }
                    match result {
                        Err(err) => v.review_failed(reason, err.to_string(), cx),
                        Ok(Step::Choose(requests)) => {
                            if let Some(picker) = &mut v.picker {
                                picker.set_results((0..requests.len()).collect());
                                picker.requests = requests;
                            }
                        }
                        Ok(Step::Checkout(target)) => {
                            v.choose_checkout(target, reason, remaining, cx)
                        }
                        Ok(Step::Ready(ready)) => v.install_external(*ready, reason, w, cx),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    // A worker can be busy decoding a response or indexing a large patch when
    // the deadline arrives. Release the UI and invalidate its result immediately.
    fn watch_external(
        &self,
        op: Operation,
        token: std::sync::Weak<()>,
        reason: LoadReason,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut delay = op.remaining().min(LOAD_TIMEOUT);
            loop {
                cx.background_executor().timer(delay).await;
                if token.strong_count() == 0 {
                    return;
                }
                let left = op.remaining();
                if left.is_zero() {
                    let _ = this.update(cx, |v, cx| {
                        v.review_load = None;
                        v.clear_progress();
                        v.review_failed(reason, op.timeout_message().into(), cx);
                    });
                    return;
                }
                // Sign-in, fetch and comparison each have their own deadline.
                delay = left.min(Duration::from_millis(200));
            }
        })
        .detach();
    }

    fn choose_checkout(
        &mut self,
        target: Target,
        reason: LoadReason,
        budget: Duration,
        cx: &mut Context<Self>,
    ) {
        let token = Arc::downgrade(self.review_load.insert(Arc::new(())));
        // GPUI's test platform has no folder chooser.
        #[cfg(test)]
        if let Some(checkout) = self.review_checkout.take() {
            return self.load_external(
                Load {
                    link: Link::Request(target),
                    checkout,
                    chosen: true,
                    reason,
                    budget,
                },
                cx,
            );
        }
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("Choose checkout for {}", target.repo).into()),
        });
        let loading = self.storage.loading();
        cx.spawn(async move |this, cx| {
            let _loading = loading;
            let choice = pick.await;
            let _ = this.update(cx, |v, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                v.review_load = None;
                match choice {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        v.load_external(
                            Load {
                                link: Link::Request(target),
                                checkout: paths[0].clone(),
                                chosen: true,
                                reason,
                                budget,
                            },
                            cx,
                        );
                    }
                    Ok(Ok(_)) => {}
                    _ => v.review_failed(
                        reason,
                        "Could not select the checkout. Try again.".into(),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn install_external(
        &mut self,
        ready: Ready,
        reason: LoadReason,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ready {
            review,
            session,
            index,
            notes,
            comments_missing,
            mapped,
        } = ready;
        let refresh = matches!(reason, LoadReason::Refresh(_));
        // A refresh can change the available remote tips without changing the diff.
        if !refresh
            || self
                .picker
                .as_ref()
                .is_some_and(|p| p.kind.segment().is_some())
        {
            self.dismiss_picker(w, cx);
        }
        self.branch_cache.invalidate();
        let unchanged = refresh
            && self.review.root == review.root
            && self.review.head == review.head
            && self.review.base == review.base
            && self.same_branches(&review);
        if !refresh {
            self.save_workspace_now(cx);
            self.switch_view(false, w, cx);
            if self.page != Page::Review {
                self.close_panel(w, cx);
            }
            w.focus(&self.focus);
        }
        if let Err(e) = self
            .storage
            .activate(&mut self.state, &review, Some(&session))
        {
            self.review_failure(e);
        }
        if !notes.is_empty() && integration::import_notes(&mut self.state, notes) {
            self.save_review(crate::store::Change::ImportedNotes);
        }
        self.copied.clear();
        if unchanged {
            self.session = Some(session);
            self.review.refs = review.refs;
            self.review.remote = review.remote;
            self.review.default_branch = review.default_branch;
            self.review.source_worktree = review.source_worktree;
            self.review.target_tip = review.target_tip;
            self.schedule_histories(cx);
            self.reset_note_layout();
            self.anchors();
            self.refresh_note_draft(None);
            self.rebuild_notes(cx);
            cx.background_spawn(async move {
                drop((review.files, index));
            })
            .detach();
        } else {
            self.begin_comparison(refresh);
            let old = std::mem::replace(&mut self.search_index, index);
            cx.background_spawn(async move { drop(old) }).detach();
            self.session = Some(session);
            self.install_comparison(review, mapped, w, cx);
        }
        if comments_missing {
            self.warn_from(
                reason.origin(),
                "The review opened, but comments could not be loaded. Refresh to retry.",
                cx,
            );
        }
        cx.notify();
    }
}
