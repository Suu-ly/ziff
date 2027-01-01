//! The saved workspace belongs to the last mounted review, never the pending request.
use super::*;
use crate::store::workspace::{Comparison, View, Workspace};
use std::path::Path;

#[derive(Default)]
pub(super) struct Workspaces {
    save: Option<Task<()>>,
    pub(super) restoring: std::sync::Weak<()>,
    pub(super) tabs: Option<View>,
    pub(super) failed: Option<PathBuf>,
    check: Option<Arc<()>>,
}

fn capture(v: &Viewer) -> Workspace {
    let r = &v.review;
    let comparison = match &v.session {
        Some(session) => Comparison::MergeRequest {
            provider: session.provider.into(),
            target: session.target.clone(),
        },
        None => Comparison::Git {
            source: r.source.clone(),
            target: r.target.clone(),
            pins: r.pins.clone(),
            remote: Box::new(r.remote.clone()),
        },
    };
    Workspace {
        comparison,
        view: View {
            group_scope: v.groups.scope.clone().filter(|_| v.groups.visible()),
            group: v.groups.active(),
            files: v.files.enabled,
            tabs: v
                .files
                .tabs
                .iter()
                .map(|t| t.path.clone().into_os_string())
                .collect(),
            active: v.files.active,
            preview: v.files.preview_tab.and_then(|id| v.files.tab_index(id)),
        },
    }
}

// Finder and the launcher may open a symlink or a directory inside a worktree.
pub(super) fn checkout_root(path: &Path) -> PathBuf {
    let Ok(path) = path.canonicalize() else {
        // A missing checkout must not silently open a parent repository.
        return path.to_owned();
    };
    path.ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(&path)
        .to_owned()
}

impl Viewer {
    pub(super) fn workspace_changed(&mut self, cx: &mut Context<Self>) {
        if self.review.head.is_empty() || !self.storage.durable() {
            return;
        }
        let timer = cx.background_executor().timer(Duration::from_millis(250));
        self.workspaces.save = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |v, cx| v.save_workspace_now(cx));
        }));
    }

    pub(super) fn save_workspace_now(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.flush_workspace() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Err(e)) = result.recv().await {
                let _ = this.update(cx, |v, cx| {
                    v.report_error(format!("Could not save workspace. {e:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn flush_workspace(
        &mut self,
    ) -> Option<async_channel::Receiver<anyhow::Result<()>>> {
        drop(self.workspaces.save.take()?);
        // A partial restore has no tab list yet. Do not replace a good record with it.
        if self.workspaces.tabs.is_some() || self.review.head.is_empty() {
            return None;
        }
        self.storage
            .save_workspace(self.review.root.clone(), capture(self))
    }

    pub(super) fn restore_view(&mut self, view: View, w: &mut Window, cx: &mut Context<Self>) {
        if view.group_scope.is_some() && view.group_scope == self.groups.scope {
            self.restore_group(view.group, cx);
        }
        self.switch_view(view.files, w, cx);
        self.workspaces.tabs = (!view.tabs.is_empty()).then_some(view);
        if self.restore_tabs(cx) {
            self.sync_tab_headers(cx);
            if self.files.enabled {
                self.files.reveal_active_file();
                self.load_active_tab(cx);
            }
        }
        if self.session.is_none() {
            self.check_remote_updates(cx);
        }
    }

    pub(super) fn restore_tabs(&mut self, cx: &mut Context<Self>) -> bool {
        if self.files.listing || self.files.error.is_some() {
            return false;
        }
        let Some(view) = self.workspaces.tabs.take() else {
            return false;
        };
        for (i, path) in view.tabs.iter().enumerate() {
            let mode = if Some(i) == view.preview {
                crate::snapshot::OpenMode::Preview
            } else {
                crate::snapshot::OpenMode::Permanent
            };
            self.files
                .open_new(Path::new(path), mode, cx.focus_handle().tab_stop(true));
        }
        if let Some(i) = view
            .active
            .and_then(|i| view.tabs.get(i))
            .and_then(|path| self.files.tab_for_path(Path::new(path)))
        {
            self.files.activate(i);
        }
        cx.notify();
        true
    }

    pub(super) fn resume_repository(
        &mut self,
        path: PathBuf,
        origin: ToastOrigin,
        cx: &mut Context<Self>,
    ) {
        let root = checkout_root(&path);
        self.save_workspace_now(cx);
        self.cancel_startup_restore();
        match self.storage.workspace(&root) {
            Ok(None) => {
                self.state.repo = root;
                self.load_repository(String::new(), String::new(), origin, cx);
            }
            Ok(Some(saved)) => self.open_saved(root, saved, None, cx),
            Err(e) => self.restore_error(root, &format!("{e:#}"), cx),
        }
    }

    pub(super) fn cancel_startup_restore(&mut self) {
        if self.workspaces.restoring.strong_count() > 0 {
            self.review_load = None;
            self.clear_progress();
        }
    }

    pub(super) fn restore_error(&mut self, root: PathBuf, message: &str, cx: &mut Context<Self>) {
        if self.review.head.is_empty() {
            self.state.repo = root.clone();
            self.load_recovery_branches(root.clone(), cx);
        }
        self.workspaces.failed = Some(root);
        self.error = format!("Could not restore workspace. {message}");
        self.toasts.restore_error(self.error.clone());
        cx.notify();
    }

    // The usual pickers read their local branches from the mounted review.
    // Keep them usable even if no review could be mounted at startup.
    fn load_recovery_branches(&self, root: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move {
            let branches = git::branches(&Default::default(), &root);
            (root, branches)
        });
        cx.spawn(async move |this, cx| {
            let (root, Ok((branches, default))) = task.await else {
                return;
            };
            let _ = this.update(cx, |v, cx| {
                if v.review.head.is_empty() && v.state.repo == root {
                    v.review.refs = branches.into();
                    v.review.default_branch = default;
                    v.branch_cache = Default::default();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn retry_workspace(&mut self, cx: &mut Context<Self>) {
        if self.draft.is_some()
            || self.group_dialog.is_some()
            || self.pending.is_some()
            || self.review_load.is_some()
        {
            self.warn("Finish the current action before retrying.", cx);
            return;
        }
        if let Some(path) = self.workspaces.failed.clone() {
            self.resume_repository(path, ToastOrigin::UserAction, cx);
        }
    }

    pub(crate) fn restore_failed(&self) -> bool {
        self.workspaces.failed.is_some()
    }

    pub(super) fn cancel_update_check(&mut self) {
        self.workspaces.check = None;
        self.toasts.clear_remote_update();
    }

    fn check_remote_updates(&mut self, cx: &mut Context<Self>) {
        let branches = git::remote_tips(&self.review);
        if branches.is_empty() {
            return;
        }
        let root = self.review.root.clone();
        let token = Arc::downgrade(self.workspaces.check.insert(Arc::new(())));
        let op = crate::operation::Operation::new(token.clone(), Duration::from_secs(15));
        let check = cx.background_spawn(async move { op.remote_changed(&root, &branches) });
        #[cfg(test)]
        let gate = self.remote_check_gate.take();
        cx.spawn(async move |this, cx| {
            if matches!(check.await, Ok(true)) {
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.recv().await;
                }
                let _ = this.update(cx, |v, cx| {
                    if token.strong_count() != 0 {
                        v.toasts.insert(
                            ToastKind::RemoteUpdate,
                            "A remote branch has changed since your last fetch.".into(),
                        );
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}
