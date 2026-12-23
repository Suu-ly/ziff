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

enum Prepared {
    Local(Box<Review>, Arc<Index>),
    External(external::Step, SessionChange),
}

fn prepare(
    request: Intent,
    directory: &Path,
    provider: Option<&dyn ReviewProvider>,
    op: &Operation,
) -> Result<Prepared> {
    match request {
        Intent::Compare {
            direct,
            source,
            target,
            source_rev,
            target_rev,
        } => {
            let mut review = git::compare_in(
                op,
                git::Comparison {
                    direct,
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
                || op.current(),
                |_, _| {},
            )?;
            let index = Index::prepare(&mut review.files, || op.current())
                .context("Comparison timed out")?;
            Ok(Prepared::Local(Box::new(review), Arc::new(index)))
        }
        Intent::OpenReview { link, selection } => {
            let provider = provider.context("Review extension unavailable")?;
            provider.validate(&link).map_err(anyhow::Error::msg)?;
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
            "base_kind": if r.pins.exact() { "target" } else { "merge-base" },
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
        let Some(mut note) = position.exact_note(&self.review) else {
            return error(
                "invalid_range",
                "Select a text range on one side of a file in the displayed diff",
            );
        };
        note.comment = message;
        self.state.notes.push(note);
        if let Err(e) = self.persist() {
            self.state.notes.pop();
            return error("save_failed", e);
        }
        self.update_notes(cx);
        json!({"status":"saved","review":id})
    }

    fn switch_conflict(&self) -> Option<Value> {
        if self.draft.is_some() {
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
        _w: &mut Window,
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
                if let Some(conflict) = self.switch_conflict() {
                    let _ = reply.send(conflict);
                    return;
                }
                let generation = self.generation;
                let provider = self.integration.as_ref().map(|i| i.provider.clone());
                let window = self.window;
                let owner = Arc::new(());
                let op = Operation::new(Arc::downgrade(&owner), Duration::from_secs(45));
                let worker = op.clone();
                let task = cx.background_spawn(async move {
                    prepare(open, &directory, provider.as_deref(), &worker)
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |v, cx| {
                            let response = if let Some(conflict) = v.switch_conflict() {
                                conflict
                            } else if generation != v.generation {
                                error("superseded", "The comparison changed during loading")
                            } else if !op.current() {
                                error("timeout", "Loading the comparison timed out")
                            } else {
                                match result {
                                    Ok(prepared) => v.install_agent_review(prepared, w, cx),
                                    Err(e) => error("load_failed", format!("{e:#}")),
                                }
                            };
                            let _ = reply.send(response);
                        });
                    });
                    drop(owner);
                })
                .detach();
            }
        }
    }

    fn install_agent_review(
        &mut self,
        prepared: Prepared,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Value {
        match prepared {
            Prepared::Local(review, index) => {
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
                self.install_comparison(*review, None, cx);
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
                        self.install_external(*ready, false, w, cx);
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
        w.focus(&self.focus);
        w.activate_window();
        cx.activate(true);
        cx.notify();
        self.agent_status()
    }
}
