use super::{automation::request, groups::click, *};
use crate::{agent::Intent, integration::Position, navigation::RefSide};
use gpui::VisualTestContext;

fn same_branch(source_rev: Option<String>, target_rev: Option<String>) -> Intent {
    Intent::Compare {
        source: "topic".into(),
        target: "topic".into(),
        direct: false,
        source_rev,
        target_rev,
    }
}

#[test]
fn root_merge_and_shallow_boundaries_use_real_parentage() {
    let repo = panels::comparison(1);
    let root = repo.path();
    let initial = git::compare(root, "main", "main").unwrap();
    assert_eq!(initial.base_kind(), "empty-tree");
    assert_eq!(initial.files.len(), 1);
    assert_eq!(initial.files[0].status, 'A');

    run(root, &["switch", "-q", "main"]);
    fs::write(root.join("main-only"), "separate\n").unwrap();
    commit(root, "first parent");
    let parent = revision_id(root, "main");
    run(root, &["merge", "--no-ff", "-qm", "merge topic", "topic"]);
    let merged = git::compare(root, "main", "main").unwrap();
    assert_eq!(merged.base_kind(), "first-parent");
    assert_eq!(merged.base, parent);
    assert_eq!(merged.files.len(), 1);
    assert_eq!(merged.files[0].name(), "file00.txt");

    let shallow = tempfile::tempdir().unwrap();
    run(
        shallow.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            "--depth=1",
            root.to_str().unwrap(),
            ".",
        ],
    );
    let boundary = crate::history::read_commit(shallow.path(), "HEAD").unwrap();
    assert!(crate::history::line_counts(shallow.path(), &boundary).is_err());
    let error = git::compare(shallow.path(), "main", "main").err().unwrap();
    assert!(error.to_string().contains("Fetch more history"), "{error}");
}

#[gpui::test]
fn cli_auto_follows_the_source_unless_the_target_is_explicit(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let tip = revision_id(root, "topic");
    let older = revision_id(root, "main");
    let send = |cx: &mut VisualTestContext, source, target| {
        request(cx, &view, root, same_branch(source, target))
    };
    let ready = send(cx, None, None);
    assert_eq!(ready["target"]["revision"], "auto", "{ready}");
    assert_eq!(ready["target"]["snapshot"], older);
    assert_eq!(ready["base_kind"], "first-parent");
    let pinned = send(cx, Some(older.clone()), None);
    assert_eq!(pinned["base_kind"], "empty-tree", "{pinned}");
    assert_eq!(pinned["source"]["commit"], older);
    let from_head = request(
        cx,
        &view,
        root,
        Intent::Compare {
            source: "HEAD".into(),
            target: "topic".into(),
            source_rev: Some(older.clone()),
            target_rev: None,
            direct: false,
        },
    );
    assert_eq!(from_head["target"]["revision"], "auto");
    let latest = send(
        cx,
        Some(older.clone()),
        Some(crate::agent::EXPLICIT_LATEST.into()),
    );
    assert_eq!(latest["target"]["revision"], "latest");
    assert_eq!(latest["target"]["snapshot"], tip);
    let identical = send(cx, Some(older.clone()), Some(older.clone()));
    assert_eq!(identical["base_kind"], "target");
    assert_eq!(identical["target"]["snapshot"], older);
    assert!(cx.update(|_, cx| view.read(cx).review.files.is_empty()));
}

#[gpui::test]
fn explicit_latest_on_both_sides_survives_refresh_and_restart(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    let latest = same_branch(None, Some(crate::agent::EXPLICIT_LATEST.into()));
    let check = |status: serde_json::Value| {
        let tip = revision_id(root, "topic");
        for side in ["source", "target"] {
            assert_eq!(status[side]["revision"], "latest", "{status}");
            assert_eq!(status[side]["snapshot"], tip);
        }
    };
    check(request(cx, &view, root, latest));
    fs::write(root.join("next"), "new changes\n").unwrap();
    commit(root, "advance topic");
    click(cx, "Refresh");
    check(request(cx, &view, root, Intent::Status));
    first.quit();
    let (view, cx) = open_profile(data.path(), None, app);
    check(request(cx, &view, root, Intent::Status));
    assert!(cx.update(|_, cx| view.read(cx).review.files.is_empty()));
    let automatic = request(cx, &view, root, same_branch(None, None));
    assert_eq!(automatic["target"]["revision"], "auto");
    assert_eq!(automatic["target"]["snapshot"], revision_id(root, "topic^"));
}

#[test]
fn auto_matches_branch_refs_instead_of_commit_ids() {
    let repo = panels::comparison(1);
    let root = repo.path();
    run(root, &["update-ref", "refs/remotes/origin/topic", "topic"]);
    for (short, full) in [
        ("topic", "refs/heads/topic"),
        ("origin/topic", "refs/remotes/origin/topic"),
    ] {
        for (source, target) in [(short, full), (full, short)] {
            let review = git::compare(root, source, target).unwrap();
            assert!(review.same_branch());
            assert!(review.pins.automatic());
            assert_eq!(review.base, revision_id(root, "topic^"));
            for side in [RefSide::Source, RefSide::Target] {
                assert_eq!(side.name(&review), short);
                let selected = review
                    .refs
                    .iter()
                    .find(|r| side.is_current_branch(&review, r))
                    .unwrap();
                assert_eq!(selected.full, full);
            }
        }
    }
    let distinct = git::compare(root, "topic", "origin/topic").unwrap();
    assert!(!distinct.same_branch());
    assert_eq!(distinct.base_kind(), "merge-base");
    assert!(distinct.files.is_empty());
}

#[gpui::test]
fn picker_auto_moves_with_the_source_and_skips_duplicates(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let parent = revision_id(root, "topic");
    fs::write(root.join("next"), "second\n").unwrap();
    commit(root, "next");
    let tip = revision_id(root, "topic");
    let (_data, view, cx) = open_view(&repo, cx);
    interactions::choose_branch(&view, cx, RefSide::Target, "topic");
    click(cx, "Target commit");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.base, parent);
        assert_eq!(
            v.revision_labels(RefSide::Target),
            ("topic", Some(git::AUTO))
        );
        let p = v.picker.as_ref().unwrap();
        assert_eq!(p.actions.auto, p.current_revision);
        assert!(p.disabled(p.actions.latest.unwrap()) && p.disabled(0));
    });
    click(cx, "commit-0");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(p.results[p.selected], 1);
    });
    cx.simulate_input(&tip);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
    cx.simulate_keystrokes("escape");
    click(cx, "Source commit");
    click(cx, "commit-1");
    let pinned = request(cx, &view, root, Intent::Status);
    assert_eq!(pinned["source"]["commit"], parent);
    assert_eq!(pinned["target"]["snapshot"], revision_id(root, "main"));
    click(cx, "Source commit");
    click(cx, "worktree-2");
    let local = request(cx, &view, root, Intent::Status);
    assert_eq!(local["source"]["revision"], "worktree");
    assert_eq!(local["target"]["revision"], "latest");
    assert_eq!(local["target"]["snapshot"], tip);
    click(cx, "Source commit");
    click(cx, "latest-0");
    assert!(cx.update(|_, cx| view.read(cx).review.pins.automatic()));
    click(cx, "Target commit");
    click(cx, "commit-1");
    click(cx, "Source commit");
    click(cx, "worktree-2");
    let manual = request(cx, &view, root, Intent::Status);
    assert_eq!(manual["target"]["revision"], "commit");
    assert_eq!(manual["target"]["snapshot"], parent);
}

#[gpui::test]
fn auto_shares_notes_but_restores_groups_by_diff_across_refresh_and_restart(
    app: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    let original = request(cx, &view, root, same_branch(None, None));
    let note = Intent::AddNote {
        review: original["review"].as_str().unwrap().into(),
        position: Position {
            path: Some("file00.txt".into()),
            side: Some(Side::Source),
            start_line: Some(1),
            end_line: Some(1),
            ..Default::default()
        },
        message: "Keep this note".into(),
    };
    assert_eq!(request(cx, &view, root, note)["status"], "saved");
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "Payments");
    fs::write(root.join("new.txt"), "new\n").unwrap();
    commit(root, "different path");
    click(cx, "Refresh");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.review.base,
            original["source"]["commit"].as_str().unwrap()
        );
        assert_eq!(v.review.head, revision_id(root, "topic"));
        assert_eq!(v.state.notes.len(), 1);
        assert!(v.anchors[0].is_none());
        assert!(v.groups.data.named.is_empty());
    });
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "New work");
    click(cx, "Target commit");
    click(cx, "commit-1");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.data.named[0].name, "New work");
    });
    click(cx, "Source commit");
    click(cx, "worktree-2");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.pins.source.as_deref(), Some(git::WORKTREE));
        assert_eq!(
            v.review.pins.target.as_deref(),
            original["source"]["commit"].as_str()
        );
        assert_eq!(v.state.notes.len(), 1);
        assert!(v.groups.data.named.is_empty());
    });
    click(cx, "Source commit");
    click(cx, "latest-0");
    click(cx, "Target commit");
    click(cx, "auto-0");
    click(cx, "Source commit");
    click(cx, "commit-1");
    first.quit();
    let (view, cx) = open_profile(data.path(), None, app);
    let saved = request(cx, &view, root, Intent::Status);
    assert_eq!(saved["target"]["revision"], "auto");
    assert_eq!(saved["source"]["revision"], "commit");
    assert_eq!(saved["source"]["snapshot"], original["source"]["snapshot"]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.state.notes.len(), 1);
        assert!(v.anchors[0].is_some());
        assert_eq!(v.groups.owner(0), 1);
        assert_eq!(v.groups.data.named[0].name, "Payments");
    });
    interactions::choose_branch(&view, cx, RefSide::Target, "main");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.state.notes.is_empty());
        assert!(v.groups.data.named.is_empty());
    });
}

#[gpui::test]
fn same_branch_in_reverse_order_and_tip_pinned_by_search(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    // Selecting the same branch must also avoid a duplicate if the
    // target was already pinned to that branch's newest commit.
    click(cx, "Target commit");
    click(cx, "commit-0");
    interactions::choose_branch(&view, cx, RefSide::Source, "main");
    let initial = request(cx, &view, root, Intent::Status);
    assert_eq!(initial["target"]["revision"], "auto");
    assert_eq!(initial["base_kind"], "empty-tree");
    let tip = revision_id(root, "main");
    click(cx, "Source commit");
    cx.simulate_input(&tip);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    run(root, &["switch", "-q", "main"]);
    fs::write(root.join("new.txt"), "next\n").unwrap();
    commit(root, "advance branch");
    click(cx, "Refresh");
    let pinned = request(cx, &view, root, Intent::Status);
    assert_eq!(pinned["source"]["revision"], "commit");
    assert_eq!(pinned["source"]["snapshot"], tip);
    assert_eq!(pinned["target"]["snapshot"], initial["target"]["snapshot"]);
    click(cx, "Target commit");
    cx.update(|_, cx| {
        let p = view.read(cx).picker.as_ref().unwrap();
        assert!(!p.disabled(0) && !p.disabled(p.actions.latest.unwrap()));
        assert!(p.disabled(1));
    });
    click(cx, "commit-0");
    click(cx, "Source commit");
    cx.update(|_, cx| {
        let p = view.read(cx).picker.as_ref().unwrap();
        assert!(p.disabled(0) && p.disabled(p.actions.latest.unwrap()));
        assert_eq!(p.current_revision, Some(1));
    });
    cx.simulate_keystrokes("escape");
    click(cx, "Target commit");
    click(cx, "auto-0");
    click(cx, "Source commit");
    click(cx, "latest-0");
    let latest = request(cx, &view, root, Intent::Status);
    assert_eq!(latest["source"]["revision"], "latest");
    assert_eq!(latest["target"]["snapshot"], tip);
    assert_eq!(latest["source"]["snapshot"], revision_id(root, "main"));
}

#[gpui::test]
fn resume_auto_ignores_a_group_tab_id_from_another_commit(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let root = repo.path();
    let original = revision_id(root, "topic");
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    request(cx, &view, root, same_branch(None, None));
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "Original");

    fs::write(root.join("new.txt"), "new\n").unwrap();
    commit(root, "new tip");
    click(cx, "Refresh");
    groups::menu(cx, "sidebar-0");
    groups::create(cx, "Later");
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 1);
    first.quit();

    // Move the branch back to the first diff while Ziff is closed. Both lists
    // have a tab numbered 1, but only the second one had that tab selected.
    run(root, &["switch", "-q", "main"]);
    run(root, &["branch", "-f", "topic", &original]);
    let (view, cx) = open_profile(data.path(), None, app);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.head, original);
        assert_eq!(v.groups.data.named[0].name, "Original");
        assert_eq!(v.groups.active(), crate::groups::UNASSIGNED);
        assert_eq!(v.shown, [1]);
    });
}
