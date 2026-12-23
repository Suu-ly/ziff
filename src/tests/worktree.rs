use super::*;
use crate::git::{RevisionPins, WORKTREE};

fn working() -> Option<String> {
    Some(WORKTREE.to_owned())
}

#[test]
fn private_snapshot_preserves_index_and_includes_working_files() {
    let repo = repository();
    let root = repo.path();
    let path = Path::new("fee.txt");
    fs::write(root.join(path), "keep\n10\n").unwrap();
    fs::write(root.join("gone"), "remove").unwrap();
    fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("branch"), "in branch").unwrap();
    commit(root, "feature");
    fs::write(root.join(path), "keep\n20\n").unwrap();
    run(root, &["add", "fee.txt"]);
    fs::write(root.join(path), "keep\n30\n").unwrap();
    fs::remove_file(root.join("gone")).unwrap();
    fs::write(root.join("new file"), "test").unwrap();
    fs::write(root.join("ignored"), "ignored").unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let objects = git::git(root, &["count-objects"]).unwrap();
    let pins = RevisionPins {
        source: working(),
        target: None,
    };
    let load = || git::compare_revisions(root, "topic", "topic", pins.clone()).unwrap();
    let review = load();
    assert_eq!(review.files.len(), 3);
    assert!(
        review
            .files
            .iter()
            .any(|f| f.path == Path::new("new file") && f.status == 'A')
    );
    assert!(
        review
            .files
            .iter()
            .any(|f| f.path == Path::new("gone") && f.status == 'D')
    );
    let full = git::compare_revisions(root, "topic", "main", pins.clone()).unwrap();
    assert_eq!(full.files.len(), 4);
    assert_eq!(load().head, review.head);
    let author = |n| crate::blame::lookup(review.object_root(), &review.head, path, n).unwrap();
    assert_eq!(author(1).author, "Reviewer");
    assert!(review.local_revision(&author(2).sha));
    let editor = crate::editor::EditorTarget::source_file(&review, path, 2);
    let cache = tempfile::tempdir().unwrap();
    assert_eq!(
        editor.resolve(cache.path()).unwrap(),
        root.join(path).canonicalize().unwrap()
    );
    fs::write(root.join(path), "keep\n40\n").unwrap();
    assert_eq!(
        fs::read(editor.resolve(cache.path()).unwrap()).unwrap(),
        b"keep\n30\n"
    );
    assert_ne!(load().head, review.head);
    assert_eq!(
        git::snapshot(review.source_root(), &review.head, path).unwrap(),
        b"keep\n30\n"
    );
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(git::git(root, &["count-objects"]).unwrap(), objects);
}

#[test]
fn direct_comparison_captures_linked_worktree_on_each_side() {
    let repo = repository();
    let linked = tempfile::tempdir().unwrap();
    let root = repo.path();
    fs::write(root.join("shared"), "old\n").unwrap();
    commit(root, "base");
    let path = linked.path().join("other branch");
    run(
        root,
        &["worktree", "add", "-qb", "other", path.to_str().unwrap()],
    );
    fs::write(root.join("shared"), "main\n").unwrap();
    fs::write(path.join("shared"), "other\n").unwrap();
    let review = git::compare_revisions(
        root,
        "other",
        "main",
        RevisionPins {
            source: working(),
            target: working(),
        },
    )
    .unwrap();
    assert!(review.pins.exact());
    assert_eq!(review.source_worktree, Some(path.canonicalize().unwrap()));
    assert_eq!(review.files.len(), 1);
    assert_eq!(
        git::snapshot(review.object_root(), &review.head, Path::new("shared")).unwrap(),
        b"other\n"
    );
    assert_eq!(
        git::snapshot(review.object_root(), &review.base, Path::new("shared")).unwrap(),
        b"main\n"
    );
    run(root, &["branch", "not-here"]);
    assert!(
        git::compare_revisions(
            root,
            "not-here",
            "main",
            RevisionPins {
                source: working(),
                target: None
            }
        )
        .is_err()
    );
}

#[gpui::test]
fn picker_tracks_worktree_above_latest_and_refreshes_without_a_commit(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let pos = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
    };
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "Source commit");
    let target = cx.update(|_, cx| {
        let v = view.read(cx);
        let picker = v.picker.as_ref().unwrap();
        assert_eq!(picker.results.first().copied(), picker.worktree_row());
        assert_eq!(picker.results[1], 0);
        assert_eq!(picker.selected, 1);
        v.review.target.clone()
    });
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    let before = cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.pins.source, working(), "{}", v.error);
        assert_eq!(v.review.target, target);
        v.review.head.clone()
    });
    fs::write(repo.path().join("new.txt"), "example\n").unwrap();
    click(cx, "Refresh");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_ne!(before, v.review.head, "{}", v.error);
        assert!(
            v.review
                .files
                .iter()
                .any(|f| f.path == Path::new("new.txt"))
        );
    });
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("new.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).files.text().unwrap().lines[0].text, "example"));
    fs::write(repo.path().join("new.txt"), "changed\n").unwrap();
    click(cx, "Refresh");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.files.text().unwrap().lines[0].text, "changed");
            v.switch_view(false, w, cx);
        })
    });
    cx.run_until_parked();
    click(cx, "Source commit");
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).review.pins.source, None));
}

#[gpui::test]
fn target_only_offers_working_files_for_its_own_checkout(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let linked = tempfile::tempdir().unwrap();
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let click = |cx: &mut gpui::VisualTestContext, name: &'static str| {
        let point = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    click(cx, "Target commit");
    let source = cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.as_ref().unwrap().worktree_row().is_none());
        v.review.head.clone()
    });
    cx.simulate_keystrokes("escape");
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
    fs::write(linked.path().join("target.txt"), "only here\n").unwrap();
    click(cx, "Refresh");
    click(cx, "Target commit");
    cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(picker.results.first().copied(), picker.worktree_row());
        assert_eq!(picker.results[1], 0);
    });
    cx.simulate_input("Uncommitted");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.pins.target, working(), "{}", v.error);
        assert_eq!(v.review.head, source);
        assert!(
            v.review
                .files
                .iter()
                .any(|f| f.path == Path::new("target.txt") && f.status == 'D')
        );
    });
}

#[gpui::test]
fn line_blame_shares_the_diff_corner_with_the_worktree_and_forwards_scrolling(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::px;
    let repo = panels::comparison(2);
    let linked = tempfile::tempdir().unwrap();
    run(repo.path(), &["switch", "-q", "main"]);
    run(
        repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            linked.path().to_str().unwrap(),
            "topic",
        ],
    );
    let (_data, view, cx) = open_view(&linked, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let pane = cx.debug_bounds("Diff pane").unwrap();
    let pill = cx.debug_bounds("Diff attribution").unwrap();
    let blame = cx.debug_bounds("Line blame").unwrap();
    let worktree = cx.debug_bounds("Source worktree").unwrap();
    let inset = cx.update(|_, cx| view.read(cx).state.zoom.px(crate::viewer::FLOATING_INSET));
    assert!((pane.right() - pill.right() - inset).abs() <= px(1.));
    assert!((pane.bottom() - pill.bottom() - inset).abs() <= px(1.));
    assert!(
        blame.right() < worktree.left() && (blame.center().y - worktree.center().y).abs() <= px(1.)
    );
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: pill.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-100.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).document_scroll().logical_scroll_top().item_ix > 0));
}
