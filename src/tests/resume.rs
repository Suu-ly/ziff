use super::automation::request;
use super::*;
use crate::{
    agent::Intent,
    viewer::{ToastKind, Viewer},
};
use gpui::{Entity, VisualTestContext};

fn flush(view: &Entity<Viewer>, cx: &mut VisualTestContext) {
    if let Some(result) = cx.update(|_, cx| view.update(cx, |v, _| v.flush_workspace())) {
        result.recv_blocking().unwrap().unwrap();
    }
}

fn compare(source: &str, target: &str) -> Intent {
    Intent::Compare {
        direct: false,
        source: source.into(),
        target: target.into(),
        source_rev: None,
        target_rev: None,
    }
}

fn updates(view: &Entity<Viewer>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.review_toasts(cx)
                .iter()
                .filter(|t| t.kind == ToastKind::RemoteUpdate && !t.exiting)
                .count()
        })
    })
}

#[gpui::test]
fn resume_direct_comparison_group_and_tabs(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let root = repo.path();
    run(root, &["branch", "other", "topic"]);
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    let old = revision_id(root, "main");
    let direct = Intent::Compare {
        direct: true,
        source: "other".into(),
        target: "main".into(),
        source_rev: None,
        target_rev: None,
    };
    assert_eq!(request(cx, &view, root, direct)["status"], "ready");
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "Payments");
    groups::click(cx, "tab-Payments");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("file01.txt"), OpenMode::Permanent, cx);
            v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Preview, cx);
            v.open_snapshot_file(Path::new("file01.txt"), OpenMode::Permanent, cx);
        })
    });
    first.quit();
    run(root, &["branch", "-f", "main", "topic"]);
    let (view, cx) = open_profile(data.path(), None, app);
    let status = request(cx, &view, root, Intent::Status);
    assert_eq!(status["source"]["branch"], "other", "{status}");
    assert_eq!(status["target"]["commit"], old);
    assert_eq!(status["base_kind"], "target");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 1);
        assert_eq!(v.shown, [0]);
        assert!(v.files.enabled);
        assert_eq!(
            v.files
                .tabs
                .iter()
                .map(|t| t.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("file01.txt"), Path::new("file00.txt")]
        );
        assert_eq!(v.files.active, Some(0));
        assert_eq!(v.files.preview_tab, Some(v.files.tabs[1].id));
    });
}

#[gpui::test]
fn resume_missing_branch_fails_without_replacing_saved_comparison(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    run(root, &["branch", "other", "topic"]);
    let (data, view, cx) = open_view(&repo, app);
    assert_eq!(
        request(cx, &view, root, compare("other", "main"))["status"],
        "ready"
    );
    flush(&view, cx);
    run(root, &["branch", "-D", "other"]);
    let (view, cx) = open_profile(data.path(), None, app);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.restore_failed());
        assert!(v.review.head.is_empty());
    });
    assert_eq!(
        request(cx, &view, root, Intent::Resume)["error"]["code"],
        "load_failed"
    );
    run(root, &["branch", "other", "topic"]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.retry_workspace(cx)));
    cx.run_until_parked();
    assert_eq!(
        request(cx, &view, root, Intent::Status)["source"]["branch"],
        "other"
    );
}

#[gpui::test]
fn resume_remote_latest_waits_for_update(app: &mut gpui::TestAppContext) {
    let (upstream, repo) = integration::remote_review_checkout();
    let root = repo.path();
    let (data, view, cx) = open_view(&repo, app);
    let before = request(cx, &view, root, compare("main", "origin/main"));
    assert_eq!(before["status"], "ready", "{before}");
    flush(&view, cx);
    run(
        upstream.path(),
        &["commit", "--allow-empty", "-qm", "new tip"],
    );
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(
        request(cx, &view, root, Intent::Status)["target"],
        before["target"]
    );
    assert_eq!(revision_id(root, "origin/main"), before["target"]["commit"]);
    assert_eq!(updates(&view, cx), 1);
    advance_animation(cx, 200);
    for step in [0, 2] {
        if step != 0 {
            cx.update(|w, cx| view.update(cx, |v, cx| v.change_zoom(step, w, cx)));
            advance_animation(cx, 200);
        }
        let rem = cx.update(|w, _| w.rem_size());
        let title = cx.debug_bounds("Update title").unwrap();
        let description = cx.debug_bounds("Update description").unwrap();
        let button = cx.debug_bounds("Update").unwrap();
        assert!((description.top() - title.bottom() - rem * 0.25).abs() <= gpui::px(1.));
        assert!((button.top() - description.bottom() - rem * 0.75).abs() <= gpui::px(1.));
    }
    groups::click(cx, "Update");
    assert_eq!(
        request(cx, &view, root, Intent::Status)["target"]["commit"],
        revision_id(upstream.path(), "main")
    );
    assert_eq!(updates(&view, cx), 0);
}

#[gpui::test]
fn resume_merge_request_uses_provider_and_target(app: &mut gpui::TestAppContext) {
    let (upstream, repo) = integration::remote_review_checkout();
    let fixture = || integration::fixture(upstream.path());
    let root = repo.path();
    let (data, view, cx) = open_with(&repo, fixture(), app);
    let status = request(
        cx,
        &view,
        root,
        Intent::OpenReview {
            link: "review:21".into(),
            selection: None,
        },
    );
    assert_eq!(status["status"], "ready", "{status}");
    flush(&view, cx);
    let (view, cx) = open_profile(data.path(), None, app);
    assert!(cx.update(|_, cx| view.read(cx).restore_failed()));
    let expired = upstream.path().join("expired-session");
    fs::write(&expired, "").unwrap();
    let (view, cx) = open_profile(data.path(), fixture(), app);
    assert!(cx.update(|_, cx| view.read(cx).error.contains("Sign in")));
    fs::remove_file(expired).unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.retry_workspace(cx)));
    cx.run_until_parked();
    let restored = request(cx, &view, root, Intent::Status);
    assert_eq!(
        restored["merge_request"], status["merge_request"],
        "{restored}"
    );
    assert_eq!(restored["source"], status["source"]);
}

#[gpui::test]
fn resume_linked_checkouts_independently_and_recapture_worktree(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let linked = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(
        root,
        &[
            "worktree",
            "add",
            "-q",
            linked.path().to_str().unwrap(),
            "main",
        ],
    );
    let (_data, view, cx) = open_view(&repo, app);
    fs::write(root.join("file00.txt"), "first local edit").unwrap();
    let working = Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "main".into(),
        source_rev: Some(git::WORKTREE.into()),
        target_rev: None,
    };
    let before = request(cx, &view, root, working);
    assert_eq!(before["source"]["revision"], "worktree", "{before}");
    assert_eq!(
        request(cx, &view, linked.path(), compare("main", "topic"))["status"],
        "ready"
    );
    fs::write(root.join("file00.txt"), "second local edit").unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    let after = request(cx, &view, &root.join("nested"), Intent::Resume);
    assert_eq!(after["source"]["revision"], "worktree", "{after}");
    assert_ne!(before["source"]["snapshot"], after["source"]["snapshot"]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_checkout(linked.path().into(), cx)));
    cx.run_until_parked();
    let other = request(cx, &view, linked.path(), Intent::Status);
    assert_eq!(other["target"]["branch"], "topic", "{other}");
    assert_eq!(other["source"]["branch"], "main");
}

#[gpui::test]
fn resume_skips_missing_files_and_protects_tabs_during_listing(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let other = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, app);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            for file in ["file00.txt", "file01.txt", "file02.txt"] {
                v.open_snapshot_file(Path::new(file), OpenMode::Permanent, cx);
            }
            assert_eq!(v.files.tabs.len(), 3);
            v.switch_view(false, w, cx);
        })
    });
    assert_eq!(
        request(cx, &view, other.path(), Intent::Resume)["status"],
        "ready"
    );
    run(root, &["rm", "-q", "file01.txt"]);
    commit(root, "remove middle file");
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| view.update(cx, |v, _| v.listing_gate = Some(gate)));
    assert_eq!(request(cx, &view, root, Intent::Resume)["status"], "ready");
    assert!(cx.update(|_, cx| view.read(cx).files.listing));
    advance_animation(cx, 350);
    assert_eq!(
        request(cx, &view, other.path(), Intent::Resume)["status"],
        "ready"
    );
    let _ = release.try_send(());
    cx.run_until_parked();
    assert_eq!(request(cx, &view, root, Intent::Resume)["status"], "ready");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled);
        assert_eq!(
            v.files
                .tabs
                .iter()
                .map(|t| t.path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("file00.txt"), Path::new("file02.txt")]
        );
        assert_eq!(v.files.active, Some(1));
    });
}

#[gpui::test]
fn resume_offline_and_pinned_remote_stays_local(app: &mut gpui::TestAppContext) {
    let (upstream, repo) = integration::remote_review_checkout();
    let root = repo.path();
    let (data, view, cx) = open_view(&repo, app);
    let status = request(cx, &view, root, compare("main", "origin/main"));
    flush(&view, cx);
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(updates(&view, cx), 0);
    assert_eq!(
        request(cx, &view, root, Intent::Status)["target"],
        status["target"]
    );
    run(
        root,
        &["remote", "set-url", "origin", "/nonexistent/ziff-upstream"],
    );
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(
        request(cx, &view, root, Intent::Status)["target"],
        status["target"]
    );
    assert_eq!(updates(&view, cx), 0);
    assert!(cx.update(|_, cx| view.read(cx).error.is_empty()));
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            upstream.path().to_str().unwrap(),
        ],
    );
    let pin = Intent::Compare {
        direct: true,
        source: "main".into(),
        target: "origin/main".into(),
        source_rev: None,
        target_rev: Some(revision_id(root, "origin/main")),
    };
    let pinned = request(cx, &view, root, pin);
    flush(&view, cx);
    run(
        upstream.path(),
        &["commit", "--allow-empty", "-qm", "new remote tip"],
    );
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(
        request(cx, &view, root, Intent::Status)["target"],
        pinned["target"]
    );
    assert_eq!(updates(&view, cx), 0);
}

#[gpui::test]
fn resume_ready_before_remote_result_and_discards_late_updates(app: &mut gpui::TestAppContext) {
    let (upstream, repo) = integration::remote_review_checkout();
    let root = repo.path();
    let other = panels::comparison(1);
    run(
        root,
        &["remote", "set-branches", "--add", "origin", "remote-topic"],
    );
    run(root, &["fetch", "-q", "origin"]);
    let (_data, view, cx) = open_view(&repo, app);
    let initial = request(
        cx,
        &view,
        root,
        compare("origin/remote-topic", "origin/main"),
    );
    assert_eq!(initial["status"], "ready", "{initial}");
    run(
        upstream.path(),
        &["commit", "--allow-empty", "-qm", "main advanced"],
    );
    run(upstream.path(), &["branch", "-f", "remote-topic", "main"]);
    for supersede in [false, true] {
        assert_eq!(
            request(cx, &view, other.path(), Intent::Resume)["status"],
            "ready"
        );
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| view.update(cx, |v, _| v.remote_check_gate = Some(gate)));
        let local = request(cx, &view, root, Intent::Resume);
        assert_eq!(local["status"], "ready", "{local}");
        assert_eq!(local["source"], initial["source"]);
        assert_eq!(local["target"], initial["target"]);
        assert_eq!(updates(&view, cx), 0);
        if supersede {
            assert_eq!(
                request(cx, &view, root, compare("main", "main"))["status"],
                "ready"
            );
        }
        release.try_send(()).unwrap();
        cx.run_until_parked();
        if supersede {
            assert_eq!(updates(&view, cx), 0);
        } else {
            assert_eq!(updates(&view, cx), 1);
            advance_animation(cx, 200);
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    let id = v
                        .review_toasts(cx)
                        .into_iter()
                        .find(|f| f.kind == ToastKind::RemoteUpdate)
                        .unwrap()
                        .id;
                    v.toasts.dismiss(id, cx.background_executor().now());
                    cx.notify();
                })
            });
            advance_animation(cx, 250);
            assert_eq!(updates(&view, cx), 0);
            assert_eq!(request(cx, &view, root, Intent::Status), local);
        }
    }
}

#[gpui::test]
fn resume_retains_untracked_remote_after_switching_one_side(app: &mut gpui::TestAppContext) {
    for pinned in [false, true] {
        let (upstream, repo) = integration::remote_review_checkout();
        let root = repo.path();
        let advance = || {
            run(upstream.path(), &["switch", "-q", "remote-topic"]);
            run(
                upstream.path(),
                &["commit", "--allow-empty", "-qm", "new tip"],
            );
        };
        // Moving the head before opening the review pins its recorded snapshot.
        if pinned {
            advance();
        }
        let (data, view, cx) = open_with(&repo, integration::fixture(upstream.path()), app);
        let status = request(
            cx,
            &view,
            root,
            Intent::OpenReview {
                link: "review:21".into(),
                selection: None,
            },
        );
        assert_eq!(status["status"], "ready", "{status}");
        interactions::choose_branch(&view, cx, crate::navigation::RefSide::Target, "main");
        let status = request(cx, &view, root, Intent::Status);
        assert!(status["merge_request"].is_null(), "{status}");
        assert_eq!(status["source"]["branch"], "origin/remote-topic");
        assert_eq!(
            status["source"]["revision"],
            if pinned { "commit" } else { "latest" }
        );
        flush(&view, cx);
        let refs = git::git(root, &["show-ref"]).unwrap();
        assert!(!String::from_utf8_lossy(&refs).contains("refs/remotes/origin/remote-topic"));
        if !pinned {
            advance();
        }
        let (view, cx) = open_profile(data.path(), None, app);
        let after = request(cx, &view, root, Intent::Status);
        assert_eq!(status["source"], after["source"], "{after}");
        assert_eq!(status["target"], after["target"]);
        if pinned {
            assert_eq!(updates(&view, cx), 0);
        } else {
            assert_eq!(updates(&view, cx), 1);
            advance_animation(cx, 200);
            groups::click(cx, "Update");
            assert_eq!(
                request(cx, &view, root, Intent::Status)["source"]["commit"],
                revision_id(upstream.path(), "remote-topic")
            );
        }
        assert_eq!(git::git(root, &["show-ref"]).unwrap(), refs);
    }
}

fn resume_with_pending_tabs(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
) -> async_channel::Sender<()> {
    let other = panels::comparison(1);
    let root = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("file01.txt"), OpenMode::Permanent, cx);
            v.open_snapshot_file(Path::new("file02.txt"), OpenMode::Preview, cx);
            v.switch_view(false, w, cx);
            v.review.root.clone()
        })
    });
    assert_eq!(
        request(cx, view, other.path(), Intent::Resume)["status"],
        "ready"
    );
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| view.update(cx, |v, _| v.listing_gate = Some(gate)));
    assert_eq!(request(cx, view, &root, Intent::Resume)["status"], "ready");
    assert!(cx.update(|_, cx| view.read(cx).files.listing));
    release
}

#[gpui::test]
fn definition_during_resume_restores_tabs_and_saves_the_destination(
    app: &mut gpui::TestAppContext,
) {
    use crate::lsp::{Definition, Position};
    let repo = panels::comparison(3);
    let (data, view, cx) = open_view(&repo, app);
    let release = resume_with_pending_tabs(&view, cx);
    let target = Definition {
        path: "file00.txt".into(),
        range: Position { line: 0, utf16: 0 }..Position { line: 0, utf16: 5 },
    };
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_definition(target, w, cx)));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| !view.read(cx).files.listing));
    release.try_send(()).unwrap();
    cx.run_until_parked();
    flush(&view, cx);
    let (view, cx) = open_profile(data.path(), None, app);
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert!(files.enabled);
        assert_eq!(files.tabs.len(), 3);
        assert_eq!(files.tab().unwrap().path, Path::new("file00.txt"));
        assert_eq!(files.tabs[0].path, Path::new("file01.txt"));
        assert_eq!(files.preview_tab, Some(files.tabs[1].id));
    });
}

#[gpui::test]
fn refresh_during_resume_restores_tabs_against_the_new_revision(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (data, view, cx) = open_view(&repo, app);
    let release = resume_with_pending_tabs(&view, cx);
    run(
        repo.path(),
        &["commit", "--allow-empty", "-qm", "new source"],
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).review.head.clone()),
        revision_id(repo.path(), "HEAD")
    );
    release.try_send(()).unwrap();
    cx.run_until_parked();
    flush(&view, cx);
    let (view, cx) = open_profile(data.path(), None, app);
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tabs.len(), 2);
        assert_eq!(files.tabs[0].path, Path::new("file01.txt"));
        assert_eq!(files.tab().unwrap().path, Path::new("file02.txt"));
        assert_eq!(files.preview_tab, Some(files.tabs[1].id));
    });
}
