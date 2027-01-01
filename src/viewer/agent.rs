//! The running viewer is the sole writer. Prepare comparisons off the UI thread,
//! then recheck the window and draft before installing the result.
use super::*;
use crate::{
    agent::{Intent, Request, error},
    integration::{Operation, Position, ReviewProvider, SessionChange},
};
use anyhow::{Context as _, Result};
use serde_json::{Value, json};
use std::path::Path;

use crate::store::workspace::{Comparison, View, Workspace};
type Reply = std::sync::mpsc::Sender<Value>;

enum Open {
    Command(Intent),
    Saved(Comparison),
}

struct Load {
    directory: PathBuf,
    open: Open,
    view: Option<View>,
    reply: Option<Reply>,
}

enum Prepared {
    Local(Box<Review>, Arc<Index>, revisions::FetchedTips),
    External(external::Step, SessionChange),
}

struct Preparation<'a> {
    directory: &'a Path,
    provider: Option<&'a dyn ReviewProvider>,
    op: &'a Operation,
    clock: &'a BackgroundExecutor,
}

impl Preparation<'_> {
    fn compare(
        &self,
        comparison: git::Comparison<'_>,
        tips: Vec<git::VerifiedTip>,
    ) -> Result<Prepared> {
        let fetched = revisions::FetchedTips {
            tips,
            at: self.clock.now(),
        };
        let op = self.op;
        op.begin_comparison()?;
        let mut review = git::compare_in(op, comparison, || op.current(), |_, _| {})?;
        op.report("Indexing changes…");
        let index =
            Index::prepare(&mut review.files, || op.current()).context("Comparison timed out")?;
        Ok(Prepared::Local(Box::new(review), Arc::new(index), fetched))
    }
}

fn prepare(request: Open, context: Preparation<'_>) -> Result<Prepared> {
    let Preparation {
        directory,
        provider,
        op,
        ..
    } = context;
    match request {
        Open::Saved(Comparison::Git {
            source,
            target,
            pins,
            remote,
        }) => {
            remote.validate_saved()?;
            context.compare(
                git::Comparison {
                    mode: git::ComparisonMode::Reload,
                    root: directory,
                    source: &source,
                    target: &target,
                    pins,
                    remote: *remote,
                    loaded: None,
                },
                Vec::new(),
            )
        }
        Open::Saved(Comparison::MergeRequest {
            provider: id,
            target,
        }) => {
            let provider = provider
                .filter(|p| p.id() == id)
                .context("Review extension unavailable")?;
            op.report("Checking your account…");
            let session = provider.authenticate(op)?;
            let step = external::prepare_saved_review(provider, op, directory.to_owned(), target)?;
            Ok(Prepared::External(step, session))
        }
        Open::Command(Intent::Compare {
            direct,
            source,
            target,
            source_rev,
            target_rev,
        }) => {
            let mode = if direct {
                git::ComparisonMode::Direct
            } else if target_rev.is_some() {
                git::ComparisonMode::Explicit
            } else {
                git::ComparisonMode::Auto
            };
            let target_rev = target_rev.filter(|rev| rev != crate::agent::EXPLICIT_LATEST);
            let tips = if source_rev.is_none() || target_rev.is_none() {
                let (refs, default) = git::branches(op, directory)?;
                let target = if target.is_empty() {
                    default.as_ref().map_or(source.as_str(), |d| &d.name)
                } else {
                    &target
                };
                let need_target_tip = target_rev.is_none()
                    && !(mode == git::ComparisonMode::Auto
                        && git::Branch::same_ref(&refs, &source, target));
                let latest = [
                    (source.as_str(), source_rev.is_none()),
                    (target, need_target_tip),
                ]
                .into_iter()
                .filter(|(_, needed)| *needed)
                .filter_map(|(name, _)| git::Branch::tracking_ref(&refs, name));
                op.fetch_latest(directory, latest)?
            } else {
                Vec::new()
            };
            context.compare(
                git::Comparison {
                    mode,
                    root: directory,
                    source: &source,
                    target: &target,
                    pins: git::RevisionPins {
                        source: source_rev,
                        target: target_rev,
                    },
                    remote: Default::default(),
                    loaded: None,
                },
                tips,
            )
        }
        Open::Command(Intent::OpenReview { link, selection }) => {
            let provider = provider.context("Review extension unavailable")?;
            provider.validate(&link).map_err(anyhow::Error::msg)?;
            op.report("Checking your account…");
            let session = provider.authenticate(op)?;
            let step = external::prepare_agent_review(
                provider,
                op,
                directory.to_owned(),
                &link,
                selection.as_deref(),
            )?;
            Ok(Prepared::External(step, session))
        }
        _ => anyhow::bail!("Expected an open request"),
    }
}

impl Viewer {
    fn agent_id(&self) -> String {
        format!("{:x}-{:x}", self.agent_instance, self.mounted_revision)
    }

    fn agent_status(&self) -> Value {
        let r = &self.review;
        if r.head.is_empty() {
            return error("no_review", "Open a comparison first");
        }
        let revision = |side: RefSide, commit: &str, displayed: &str| {
            let pin = side.pin(self.display_pins());
            let kind = match pin {
                Some(git::WORKTREE) => "worktree",
                Some(git::AUTO) => "auto",
                Some(_) => "commit",
                None => "latest",
            };
            json!({"branch":side.name(r),"revision":kind,"commit":commit,"snapshot":displayed})
        };
        json!({
            "status": "ready",
            "review": self.agent_id(),
            "directory": r.root,
            "source": revision(RefSide::Source, &r.source_commit, &r.head),
            "target": revision(RefSide::Target, &r.target_tip, &r.base),
            "base_kind": r.base_kind(),
            "merge_request": self.session.as_ref().map(|s| &s.target),
            "draft_open": self.draft.is_some()
        })
    }

    fn agent_note(
        &mut self,
        id: &str,
        position: Position,
        message: String,
        cx: &mut Context<Self>,
    ) -> Value {
        if self.review.head.is_empty() || self.agent_id() != id {
            return error(
                "stale_review",
                "The comparison changed. Inspect ziff status before retrying.",
            );
        }
        if !self.storage.durable() {
            return error(
                "save_failed",
                "Review changes are in memory only. The command was not applied.",
            );
        }
        let Some(mut note) = position.exact_note(&self.review) else {
            return error(
                "invalid_range",
                "Select a text range on one side of a file in the displayed diff",
            );
        };
        note.comment = message;
        self.state.notes.push(note);
        if let Err(e) = self
            .storage
            .write(&mut self.state, crate::store::Change::Notes)
        {
            self.state.notes.pop();
            return error("save_failed", e);
        }
        self.update_notes(cx);
        json!({"status":"saved","review":id})
    }

    fn group_request_error(&self, review: &str) -> Option<Value> {
        if self.pending.is_some() || self.review_load.is_some() {
            return Some(error("busy", "A comparison is loading"));
        }
        if self.review.head.is_empty() || self.agent_id() != review {
            return Some(error(
                "stale_review",
                "The comparison changed. Inspect ziff status before retrying.",
            ));
        }
        None
    }

    fn agent_group_list(&self, review: &str, cursor: Option<&str>) -> Value {
        if let Some(err) = self.group_request_error(review) {
            return err;
        }
        let version = self.groups.version;
        let groups = &self.groups.data.named;
        let files = &self.review.files;
        let count = groups.len().max(files.len());
        let mut start = 0;
        if let Some(cursor) = cursor {
            let Some((v, offset)) = cursor
                .split_once(':')
                .and_then(|(v, i)| Some((v.parse::<u64>().ok()?, i.parse::<usize>().ok()?)))
            else {
                return error("invalid_cursor", "Use next_cursor from group list");
            };
            if v != version {
                return error("stale_groups", "Groups changed. Restart group list.");
            }
            if offset >= count {
                return error("invalid_cursor", "Cursor past last page");
            }
            start = offset;
        }
        // Bound both arrays, including when there are more groups than files.
        let end = (start + 128).min(count);
        let listed: Vec<_> = files
            .iter()
            .enumerate()
            .take(end)
            .skip(start)
            .map(|(id, file)| {
                let group = self.groups.owner(id);
                json!({
                    "id": id,
                    "path": file.path.to_string_lossy(),
                    "status": file.status,
                    "group_id": (group != crate::groups::UNASSIGNED).then_some(group)
                })
            })
            .collect();
        json!({
            "status": "ready", "review": review, "version": version, "files": listed,
            "groups": &groups[start.min(groups.len())..end.min(groups.len())],
            "next_cursor": (end < count).then(|| format!("{version}:{end}"))
        })
    }

    fn agent_group_apply(
        &mut self,
        review: &str,
        version: u64,
        plan: crate::groups::GroupPlan,
        cx: &mut Context<Self>,
    ) -> Value {
        if let Some(err) = self.group_request_error(review) {
            return err;
        }
        if version != self.groups.version {
            return error(
                "stale_groups",
                "Groups changed. Inspect ziff group list before retrying.",
            );
        }
        if self.group_dialog.is_some() {
            return error("busy", "A group dialog is open");
        }
        if !self.storage.durable() {
            return error(
                "save_failed",
                "Review changes are in memory only. The command was not applied.",
            );
        }
        let next = match plan.apply(&self.review, &self.groups.data) {
            Ok(next) => next,
            Err(e) => return error("invalid_group_plan", e),
        };
        if let Err(e) = self.commit_groups(next, groups::WriteMode::Durable, cx) {
            return error("save_failed", e);
        }
        json!({
            "status": "saved", "review": review, "version": self.groups.version,
            "group_count": self.groups.data.named.len(),
            "assigned_count": self.groups.assigned_count()
        })
    }

    fn switch_conflict(&self) -> Option<Value> {
        if self.group_dialog.is_some() {
            Some(error("busy", "A group dialog is open"))
        } else if self.draft.is_some() {
            Some(error(
                "draft_open",
                "Save or cancel the current note before changing reviews",
            ))
        } else if self.review_load.is_some()
            || (self.pending.is_some() && !self.review.head.is_empty())
        {
            Some(error("busy", "A comparison is loading"))
        } else {
            None
        }
    }

    pub(crate) fn agent_request(
        &mut self,
        request: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Request {
            intent,
            directory,
            reply,
        } = request;
        match intent {
            Intent::Status => {
                let status = if self.pending.is_some() || self.review_load.is_some() {
                    json!({"status":"loading"})
                } else {
                    self.agent_status()
                };
                let _ = reply.send(status);
            }
            Intent::GroupList { review, cursor } => {
                let _ = reply.send(self.agent_group_list(&review, cursor.as_deref()));
            }
            Intent::GroupApply {
                review,
                version,
                plan,
            } => {
                let _ = reply.send(self.agent_group_apply(&review, version, plan, cx));
            }
            Intent::AddNote {
                review,
                position,
                message,
            } => {
                let status = if self.pending.is_some() || self.review_load.is_some() {
                    error("busy", "A comparison is loading")
                } else {
                    self.agent_note(&review, position, message, cx)
                };
                let _ = reply.send(status);
            }
            open => {
                self.cancel_startup_restore();
                if let Some(conflict) = self.switch_conflict() {
                    let _ = reply.send(conflict);
                    return;
                }
                if matches!(open, Intent::Resume) {
                    let root = resume::checkout_root(&directory);
                    if self.review.root == root && !self.review.head.is_empty() {
                        w.activate_window();
                        cx.activate(true);
                        let _ = reply.send(self.agent_status());
                        return;
                    }
                    match self.storage.workspace(&root) {
                        Ok(Some(saved)) => return self.open_saved(root, saved, Some(reply), cx),
                        Err(e) => {
                            self.restore_error(root, &format!("{e:#}"), cx);
                            let _ = reply.send(error("load_failed", e));
                            return;
                        }
                        Ok(None) => {}
                    }
                }
                let command = match open {
                    Intent::Resume => Intent::Compare {
                        direct: false,
                        source: String::new(),
                        target: String::new(),
                        source_rev: None,
                        target_rev: None,
                    },
                    command => command,
                };
                self.start_open(
                    Load {
                        directory,
                        open: Open::Command(command),
                        view: None,
                        reply: Some(reply),
                    },
                    cx,
                );
            }
        }
    }

    pub(super) fn open_saved(
        &mut self,
        directory: PathBuf,
        saved: Workspace,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(
            Load {
                directory,
                open: Open::Saved(saved.comparison),
                view: Some(saved.view),
                reply,
            },
            cx,
        );
    }

    fn start_open(&mut self, load: Load, cx: &mut Context<Self>) {
        let Load {
            directory,
            open,
            view,
            reply,
        } = load;
        // A late launch request takes precedence over the initial default comparison.
        if self.pending.is_some() {
            self.begin_comparison(false);
            self.pending = None;
        }
        self.cancel_update_check();
        let restoring = reply.is_none();
        let send = move |response| {
            if let Some(reply) = &reply {
                let _ = reply.send(response);
            }
        };
        let generation = self.generation;
        let provider = self.integration.as_ref().map(|i| i.provider.clone());
        let window = self.window;
        let token = Arc::downgrade(self.review_load.insert(Arc::new(())));
        if restoring {
            self.workspaces.restoring = token.clone();
        }
        let api_budget = matches!(
            open,
            Open::Command(Intent::OpenReview { .. }) | Open::Saved(Comparison::MergeRequest { .. })
        )
        .then_some(external::LOAD_TIMEOUT);
        let mut op = Operation::cli(token.clone(), api_budget);
        self.track_progress(&mut op, token.clone(), cx);
        cx.notify();
        let worker = op.clone();
        let clock = cx.background_executor().clone();
        let root = directory.clone();
        let task = cx.background_spawn(async move {
            prepare(
                open,
                Preparation {
                    directory: &directory,
                    provider: provider.as_deref(),
                    op: &worker,
                    clock: &clock,
                },
            )
        });
        let loading = self.storage.loading();
        cx.spawn(async move |this, cx| {
            let _loading = loading;
            let result = task.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |v, cx| {
                    if generation != v.generation {
                        send(error("superseded", "The comparison changed during loading"));
                        return;
                    }
                    if token.strong_count() == 0 {
                        send(error("cancelled", "Loading cancelled"));
                        return;
                    }
                    v.review_load = None;
                    v.clear_progress();
                    cx.notify();
                    if let Some(conflict) = v.switch_conflict() {
                        send(conflict);
                        return;
                    }
                    let (code, message) = if op.remaining().is_zero() {
                        ("timeout", op.timeout_message().to_owned())
                    } else {
                        match result {
                            Ok(prepared) => {
                                send(v.install_agent_review(prepared, view, w, cx));
                                return;
                            }
                            Err(e) => ("load_failed", format!("{e:#}")),
                        }
                    };
                    if view.is_some() {
                        v.restore_error(root, &message, cx);
                    }
                    send(error(code, message));
                });
            });
        })
        .detach();
    }

    fn install_agent_review(
        &mut self,
        prepared: Prepared,
        view: Option<View>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Value {
        self.error.clear();
        match prepared {
            Prepared::Local(review, index, fetched) => {
                self.save_workspace_now(cx);
                self.dismiss_picker(w, cx);
                self.switch_view(false, w, cx);
                if self.page != Page::Review {
                    self.close_panel(w, cx);
                }
                self.pending = None;
                self.begin_comparison(false);
                self.session = None;
                let old = std::mem::replace(&mut self.search_index, index);
                cx.background_spawn(async move { drop(old) }).detach();
                self.install_comparison(*review, None, w, cx);
                self.branch_cache.record_fetch(fetched);
            }
            Prepared::External(step, session) => {
                if session == SessionChange::SignedIn
                    && let Some(i) = &self.integration
                {
                    i.ui.signed_in(cx);
                }
                match step {
                    external::Step::Ready(ready) => {
                        self.pending = None;
                        self.install_external(*ready, external::LoadReason::Agent, w, cx);
                    }
                    external::Step::Choose(choices) => {
                        let choices: Vec<_> = choices
                            .iter()
                            .map(|c| json!({"id":external::choice_id(&c.target),"label":c.label}))
                            .collect();
                        return json!({"status":"choose","choices":choices});
                    }
                    external::Step::Checkout(target) => {
                        return json!({"status":"checkout_required","target":target});
                    }
                }
            }
        }
        if let Some(view) = view {
            self.restore_view(view, w, cx);
        }
        w.focus(&self.focus);
        w.activate_window();
        cx.activate(true);
        cx.notify();
        self.agent_status()
    }
}
