use super::*;
use crate::{
    agent::{Intent, Request},
    integration::Position,
    viewer::Viewer,
};
use gpui::{Entity, VisualTestContext};
use serde_json::Value;

pub(super) fn request(
    cx: &mut VisualTestContext,
    view: &Entity<Viewer>,
    directory: &Path,
    intent: Intent,
) -> Value {
    let (reply, result) = std::sync::mpsc::channel();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.agent_request(
                Request {
                    directory: directory.into(),
                    intent,
                    reply,
                },
                w,
                cx,
            )
        })
    });
    cx.run_until_parked();
    result.try_recv().unwrap()
}

#[gpui::test]
fn cancelling_a_cli_load_reports_cancellation_and_preserves_the_view(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_with(&repo, integration::fixture(root), cx);
    let before = request(cx, &view, root, Intent::Status);
    let (reply, result) = std::sync::mpsc::channel();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let intent = Intent::OpenReview {
                link: "review:slow".into(),
                selection: None,
            };
            v.agent_request(
                Request {
                    directory: root.into(),
                    intent,
                    reply,
                },
                w,
                cx,
            );
            let (_, token) = v.load_progress().unwrap();
            v.cancel_load(&token, w, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(result.try_recv().unwrap()["error"]["code"], "cancelled");
    assert_eq!(request(cx, &view, root, Intent::Status), before);
}

#[gpui::test]
fn cli_latest_fetches_the_implicit_default_and_preserves_pins(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = integration::remote_review_checkout();
    let root = checkout.path();
    let origin = upstream.path();
    let (_data, view, cx) = open_view(&checkout, cx);
    let compare = |cx: &mut VisualTestContext, target: &str, target_rev| {
        request(
            cx,
            &view,
            root,
            Intent::Compare {
                direct: false,
                source: "main".into(),
                target: target.into(),
                source_rev: None,
                target_rev,
            },
        )
    };
    let old = revision_id(root, "origin/main");
    run(origin, &["commit", "--allow-empty", "-qm", "new default"]);
    let tip = revision_id(origin, "main");
    let pinned = compare(cx, "", Some(old.clone()));
    assert_eq!(pinned["target"]["commit"], old, "{pinned}");
    assert_eq!(revision_id(root, "origin/main"), old);

    let implicit = compare(cx, "", None);
    assert_eq!(implicit["target"]["commit"], tip, "{implicit}");
    run(origin, &["commit", "--allow-empty", "-qm", "newer default"]);
    interactions::choose_branch(
        &view,
        cx,
        crate::navigation::RefSide::Source,
        "remote-topic",
    );
    assert_eq!(revision_id(root, "origin/main"), tip);
    let explicit = compare(cx, "origin/main", None);
    assert_eq!(
        explicit["target"]["commit"],
        revision_id(origin, "main"),
        "{explicit}"
    );
}

#[gpui::test]
fn cli_latest_rejects_a_skipped_shallow_update(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = integration::remote_review_checkout();
    let root = checkout.path();
    let (_data, view, cx) = open_view(&checkout, cx);
    let before = request(cx, &view, root, Intent::Status);
    let old = revision_id(root, "origin/main");
    run(
        upstream.path(),
        &["commit", "--allow-empty", "-qm", "new root"],
    );
    let shallow = tempfile::tempdir().unwrap();
    run(
        shallow.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            "--depth=1",
            upstream.path().to_str().unwrap(),
            ".",
        ],
    );
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            shallow.path().to_str().unwrap(),
        ],
    );
    // Git can exit successfully while skipping a ref that requires new shallow roots.
    let reply = request(
        cx,
        &view,
        root,
        Intent::Compare {
            direct: false,
            source: "main".into(),
            target: "origin/main".into(),
            source_rev: None,
            target_rev: None,
        },
    );
    assert_eq!(reply["error"]["code"], "load_failed", "{reply}");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("origin/main")
    );
    assert_eq!(revision_id(root, "origin/main"), old);
    assert_eq!(request(cx, &view, root, Intent::Status), before);
}

#[gpui::test]
fn remote_comparisons_verify_each_remote_and_skip_pins(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = integration::remote_review_checkout();
    let origin = upstream.path();
    let root = checkout.path();
    run(root, &["remote", "add", "team", origin.to_str().unwrap()]);
    run(
        root,
        &[
            "update-ref",
            "refs/remotes/team/remote-topic",
            "origin/main",
        ],
    );
    let (_data, view, cx) = open_view(&checkout, cx);
    run(
        origin,
        &["commit", "--allow-empty", "-qm", "updated target"],
    );
    let rev = |name| revision_id(origin, name);
    let send = |cx: &mut VisualTestContext, source_rev| {
        request(
            cx,
            &view,
            root,
            Intent::Compare {
                direct: false,
                source: "team/remote-topic".into(),
                target: "origin/main".into(),
                source_rev,
                target_rev: None,
            },
        )
    };
    let ready = send(cx, None);
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["source"]["commit"], rev("remote-topic"));
    assert_eq!(ready["target"]["commit"], rev("main"));
    run(
        root,
        &[
            "remote",
            "set-url",
            "team",
            root.join("missing").to_str().unwrap(),
        ],
    );
    let offline = send(cx, None);
    assert!(
        offline["error"]["message"]
            .as_str()
            .unwrap()
            .contains("team/remote-topic")
    );
    assert_eq!(request(cx, &view, root, Intent::Status), ready);
    let pinned = send(cx, Some(rev("remote-topic")));
    assert_eq!(pinned["status"], "ready", "{pinned}");
    assert_eq!(pinned["source"]["revision"], "commit");
}

#[gpui::test]
fn local_actions_follow_the_mounted_snapshot_and_save_exact_notes(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    fs::write(root.join("new.txt"), "a😀b\nnext\n").unwrap();
    let (data, view, cx) = open_view(&repo, cx);
    let send = |cx: &mut VisualTestContext, intent| request(cx, &view, root, intent);
    let open = || Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "main".into(),
        source_rev: Some(git::WORKTREE.into()),
        target_rev: None,
    };
    let before = send(cx, Intent::Status);
    let ready = send(cx, open());
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["source"]["revision"], "worktree");
    assert_eq!(ready["target"]["branch"], "main");
    assert_eq!(ready, send(cx, Intent::Status));
    assert_ne!(ready["review"], before["review"]);
    let note = |start| Intent::AddNote {
        review: ready["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("new.txt".into()),
            side: Some(Side::Source),
            start_line: Some(1),
            end_line: Some(1),
            start_column: Some(start),
            end_column: Some(4),
            ..Default::default()
        },
        message: "Check this".into(),
    };
    assert_eq!(send(cx, note(3))["error"]["code"], "invalid_range");
    assert_eq!(send(cx, note(2))["status"], "saved");
    let base = Intent::AddNote {
        review: ready["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("file00.txt".into()),
            side: Some(Side::Base),
            start_line: Some(1),
            end_line: Some(1),
            ..Default::default()
        },
        message: "Deletion".into(),
    };
    assert_eq!(send(cx, base)["status"], "saved");
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes.len(), 2);
    assert_eq!(saved.notes[0].excerpt, "😀");
    assert_eq!(saved.notes[0].comment, "Check this");
    assert_eq!(saved.notes[1].excerpt, "base");
    assert!(saved.notes.iter().all(|n| n.origin.is_none()));
    fs::write(root.join("new.txt"), "updated\n").unwrap();
    let button = cx.debug_bounds("Refresh").unwrap().center();
    cx.simulate_click(button, Default::default());
    cx.run_until_parked();
    assert_ne!(send(cx, Intent::Status)["review"], ready["review"]);
    assert_eq!(send(cx, note(2))["error"]["code"], "stale_review");
    assert_eq!(State::load(data.path()).unwrap().notes.len(), 2);
}

#[gpui::test]
fn failed_opens_and_drafts_preserve_the_active_review(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let send = |cx: &mut VisualTestContext, intent| request(cx, &view, repo.path(), intent);
    let initial = send(cx, Intent::Status);
    let open = |source: &str| Intent::Compare {
        direct: false,
        source: source.into(),
        target: "main".into(),
        source_rev: None,
        target_rev: None,
    };
    assert_eq!(send(cx, open("missing"))["error"]["code"], "load_failed");
    assert_eq!(initial, send(cx, Intent::Status));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let start = Pos {
                file: 0,
                side: Side::Source,
                line: v.review.files[0]
                    .lines
                    .iter()
                    .position(|l| l.new == Some(1))
                    .unwrap(),
                byte: 0,
            };
            v.begin_range_note((start, Pos { byte: 1, ..start }), w, cx);
        })
    });
    assert_eq!(send(cx, open("main"))["error"]["code"], "draft_open");
    let after = send(cx, Intent::Status);
    assert_eq!(after["review"], initial["review"]);
    assert_eq!(after["draft_open"], true);
}

#[gpui::test]
fn direct_commit_ids_select_matching_branches_and_stay_pinned(cx: &mut gpui::TestAppContext) {
    use crate::navigation::RefSide;

    let repo = panels::comparison(1);
    let root = repo.path();
    let source = revision_id(root, "topic");
    let target = revision_id(root, "main");
    run(root, &["update-ref", "refs/remotes/origin/topic", "topic"]);
    let (_data, view, cx) = open_view(&repo, cx);
    let ready = request(
        cx,
        &view,
        root,
        Intent::Compare {
            direct: true,
            source: source.clone(),
            target: target.clone(),
            source_rev: None,
            target_rev: None,
        },
    );
    assert_eq!(ready["status"], "ready", "{ready}");
    for (side, branch, commit) in [
        (RefSide::Source, "topic", source.as_str()),
        (RefSide::Target, "main", target.as_str()),
    ] {
        groups::click(cx, side.caption());
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.revision_labels(side), (branch, Some(commit)));
            let picker = v.picker.as_ref().unwrap();
            assert_eq!(
                picker.branches[picker.current_revision.unwrap()].name,
                branch
            );
        });
        cx.simulate_keystrokes("escape");
    }

    run(root, &["commit", "--allow-empty", "-qm", "advance topic"]);
    run(root, &["branch", "-f", "main", "topic"]);
    groups::click(cx, "Refresh");
    let refreshed = request(cx, &view, root, Intent::Status);
    assert_eq!(refreshed["source"]["branch"], "topic");
    assert_eq!(refreshed["target"]["branch"], "main");
    assert_eq!(refreshed["source"]["snapshot"], source);
    assert_eq!(refreshed["target"]["snapshot"], target);
}

#[gpui::test]
fn inferred_and_manual_pins_share_a_review_even_after_branch_deletion(
    app: &mut gpui::TestAppContext,
) {
    use crate::navigation::RefSide;

    let repo = panels::comparison(1);
    let root = repo.path();
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    let source = revision_id(root, "topic");
    let target = revision_id(root, "main");
    let direct = || Intent::Compare {
        direct: true,
        source: source[..12].into(),
        target: target[..12].into(),
        source_rev: None,
        target_rev: None,
    };
    let ready = request(cx, &view, root, direct());
    assert_eq!(ready["source"]["branch"], "topic");
    assert_eq!(ready["target"]["branch"], "main");
    let note = Intent::AddNote {
        review: ready["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("file00.txt".into()),
            side: Some(Side::Source),
            start_line: Some(1),
            end_line: Some(1),
            ..Default::default()
        },
        message: "Shared note".into(),
    };
    assert_eq!(request(cx, &view, root, note)["status"], "saved");
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "Payments");
    let check = |v: &Viewer| {
        assert_eq!(v.review.head, source);
        assert_eq!(v.review.base, target);
        assert_eq!(v.review.source, "topic");
        assert_eq!(v.review.target, "main");
        assert_eq!(v.state.notes[0].comment, "Shared note");
        assert_eq!(v.groups.owner(0), 1);
    };

    interactions::choose_branch(&view, cx, RefSide::Target, "topic");
    assert!(cx.update(|_, cx| view.read(cx).state.notes.is_empty()));
    interactions::choose_branch(&view, cx, RefSide::Target, "main");
    groups::click(cx, "Target commit");
    groups::click(cx, "commit-0");
    cx.update(|_, cx| check(view.read(cx)));

    assert_eq!(request(cx, &view, root, direct())["status"], "ready");
    run(root, &["branch", "-f", "main", "topic"]);
    groups::click(cx, "Refresh");
    cx.update(|_, cx| check(view.read(cx)));
    run(root, &["branch", "-d", "main"]);
    groups::click(cx, "Refresh");
    cx.update(|_, cx| {
        let v = view.read(cx);
        check(v);
        assert_eq!(v.revision_labels(RefSide::Target).0, "Detached");
    });
    first.quit();
    let (view, cx) = open_profile(data.path(), None, app);
    groups::click(cx, "Target commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        check(v);
        assert_eq!(
            v.revision_labels(RefSide::Target),
            ("Detached", Some(target.as_str()))
        );
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.commits[0].sha, target);
        assert_eq!(picker.current_revision, Some(0));
        assert!(picker.actions.latest.is_none());
        assert!(picker.worktree_row().is_none());
    });
    cx.simulate_keystrokes("escape");
    let missing = Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "main".into(),
        source_rev: None,
        target_rev: Some(target.clone()),
    };
    assert_eq!(
        request(cx, &view, root, missing)["error"]["code"],
        "load_failed"
    );
    let fresh = request(cx, &view, root, direct());
    assert_eq!(fresh["target"]["branch"], target);
    assert!(cx.update(|_, cx| view.read(cx).state.notes.is_empty()));
}

#[gpui::test]
fn direct_commit_ids_require_a_unique_tip_for_a_branch_label(cx: &mut gpui::TestAppContext) {
    use crate::navigation::RefSide;

    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let source = revision_id(root, "topic");
    let target = revision_id(root, "main");
    run(root, &["branch", "other", "topic"]);
    run(root, &["update-ref", "refs/remotes/origin/main", "main"]);
    run(root, &["branch", "-d", "main"]);
    let compare = |cx: &mut VisualTestContext| {
        request(
            cx,
            &view,
            root,
            Intent::Compare {
                direct: true,
                source: source.clone(),
                target: target[..12].into(),
                source_rev: None,
                target_rev: None,
            },
        )
    };
    let ready = compare(cx);
    assert_eq!(ready["status"], "ready", "{ready}");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.revision_labels(RefSide::Source),
            ("Detached", Some(source.as_str()))
        );
        assert_eq!(
            v.revision_labels(RefSide::Target),
            ("origin/main", Some(target.as_str()))
        );
    });

    groups::click(cx, "Source commit");
    cx.update(|_, cx| {
        let p = view.read(cx).picker.as_ref().unwrap();
        assert!(p.actions.latest.is_none());
        assert_eq!(p.current_revision, Some(0));
    });
    cx.simulate_keystrokes("escape");
    // A newly unique match must not move a saved detached review to a
    // different set of notes on refresh. Only a fresh command infers it.
    run(root, &["branch", "-d", "other"]);
    groups::click(cx, "Refresh");
    let refreshed = request(cx, &view, root, Intent::Status);
    assert_eq!(refreshed["source"]["branch"], source);
    run(root, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let ready = compare(cx);
    assert_eq!(ready["source"]["branch"], "topic");
    assert_eq!(ready["status"], "ready", "{ready}");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).revision_labels(RefSide::Target),
            ("Detached", Some(target.as_str()))
        );
    });
}

#[gpui::test]
fn explicitly_pinned_commits_stay_visible_in_the_branch_history(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let ready = request(
        cx,
        &view,
        repo.path(),
        Intent::Compare {
            direct: false,
            source: "topic".into(),
            target: "main".into(),
            source_rev: Some("HEAD~1".into()),
            target_rev: Some("main".into()),
        },
    );
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["source"]["branch"], "topic");
    assert_eq!(ready["source"]["commit"], ready["target"]["commit"]);
    assert_eq!(ready["base_kind"], "target");
    let open = |cx: &mut VisualTestContext, name: &'static str| {
        let point = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    open(cx, "Source commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.current_revision, Some(1));
        assert_eq!(picker.selected, 3);
        assert_eq!(picker.commits[1].sha, v.review.head);
    });
    cx.simulate_keystrokes("escape");
    open(cx, "Target commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.current_revision, Some(0));
        assert_eq!(picker.selected, 1);
    });
}
