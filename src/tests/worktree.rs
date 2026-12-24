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
    let counts = crate::history::worktree_line_counts(&Default::default(), root, "topic").unwrap();
    assert_eq!(counts, (2, 2));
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

fn local_review(root: &Path, counts: (usize, usize)) -> git::Review {
    let index = fs::read(root.join(".git/index")).unwrap();
    let objects = git::git(root, &["count-objects"]).unwrap();
    let review = git::compare_revisions(
        root,
        "main",
        "main",
        RevisionPins {
            source: working(),
            target: None,
        },
    )
    .unwrap();
    let picker = crate::history::worktree_line_counts(&Default::default(), root, "main").unwrap();
    assert_eq!(picker, counts);
    assert_eq!(
        review.files.iter().map(|f| f.added).sum::<usize>(),
        counts.0
    );
    assert_eq!(
        review.files.iter().map(|f| f.removed).sum::<usize>(),
        counts.1
    );
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(git::git(root, &["count-objects"]).unwrap(), objects);
    review
}

#[test]
fn sparse_and_ignored_paths_keep_their_index_semantics() {
    let repo = repository();
    let root = repo.path();
    fs::create_dir(root.join("hidden")).unwrap();
    fs::write(root.join("hidden/file"), "original\n").unwrap();
    fs::write(root.join("visible"), "staged\n").unwrap();
    fs::write(root.join("ignored"), "tracked\n").unwrap();
    commit(root, "base");
    run(root, &["sparse-checkout", "set", "--cone", "other"]);
    assert!(!root.join("hidden/file").exists());
    let blob = String::from_utf8(git::git(root, &["rev-parse", "HEAD:visible"]).unwrap()).unwrap();
    run(
        root,
        &[
            "update-index",
            "--cacheinfo",
            "100644",
            blob.trim(),
            "hidden/file",
        ],
    );
    run(root, &["update-index", "--skip-worktree", "hidden/file"]);
    fs::write(root.join(".git/info/exclude"), "ignored\n").unwrap();
    run(root, &["rm", "-q", "--cached", "ignored"]);
    fs::write(root.join("visible"), "edited\n").unwrap();
    std::os::unix::fs::symlink("visible", root.join("link")).unwrap();
    let review = local_review(root, (3, 3));
    let read = |path: &str| git::snapshot(review.source_root(), &review.head, Path::new(path));
    assert_eq!(read("hidden/file").unwrap(), b"staged\n");
    assert_eq!(read("visible").unwrap(), b"edited\n");
    assert_eq!(read("link").unwrap(), b"visible");
    assert!(read("ignored").is_err());
}

#[test]
fn filtered_snapshots_and_counts_use_the_final_working_bytes() {
    let repo = repository();
    let root = repo.path();
    let path = Path::new("case.txt");
    run(root, &["config", "filter.upper.clean", "tr a-z A-Z"]);
    fs::write(root.join(".gitattributes"), "*.txt filter=upper\n").unwrap();
    fs::write(root.join(path), "first\nsecond\n").unwrap();
    commit(root, "normalized");
    let check = |text: &str, counts| {
        let review = local_review(root, counts);
        assert_eq!(
            git::snapshot(review.source_root(), &review.head, path).unwrap(),
            text.as_bytes()
        );
        review
    };
    fs::write(root.join(path), "first\nupdated\n").unwrap();
    check("first\nupdated\n", (2, 2));
    run(root, &["add", "case.txt"]);
    assert_eq!(
        git::git(root, &["show", ":case.txt"]).unwrap(),
        b"FIRST\nUPDATED\n"
    );
    check("first\nupdated\n", (2, 2));
    fs::write(root.join(path), "first\nfinal\nextra\n").unwrap();
    let new = Path::new("new\nfile.txt");
    fs::write(root.join(new), "added\n").unwrap();
    let review = check("first\nfinal\nextra\n", (4, 2));
    assert_eq!(
        git::snapshot(review.source_root(), &review.head, new).unwrap(),
        b"added\n"
    );
}

#[test]
fn clean_conversions_reuse_committed_blobs_even_after_a_timestamp_change() {
    let repo = repository();
    let root = repo.path();
    run(
        root,
        &["config", "filter.expand.clean", "sed 's/^prefix-//'"],
    );
    run(
        root,
        &["config", "filter.expand.smudge", "sed 's/^/prefix-/'"],
    );
    fs::write(
        root.join(".gitattributes"),
        "expanded filter=expand\nlines text eol=crlf\n",
    )
    .unwrap();
    fs::write(root.join("expanded"), "prefix-content\n").unwrap();
    fs::write(root.join("lines"), "first\r\nsecond\r\n").unwrap();
    commit(root, "converted files");
    for name in ["expanded", "lines"] {
        fs::File::open(root.join(name))
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
    }
    assert!(local_review(root, (0, 0)).files.is_empty());
    fs::write(root.join("lines"), "first\r\nedited\r\n").unwrap();
    let review = local_review(root, (2, 2));
    assert_eq!(review.files.len(), 1);
    assert_eq!(
        git::snapshot(review.source_root(), &review.head, Path::new("lines")).unwrap(),
        b"first\r\nedited\r\n"
    );
}

#[test]
fn lfs_checkouts_keep_clean_pointers_and_show_local_edits() {
    if !Command::new("git-lfs")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let repo = repository();
    let root = repo.path();
    run(
        root,
        &["config", "filter.lfs.process", "git-lfs filter-process"],
    );
    run(root, &["config", "filter.lfs.required", "true"]);
    fs::write(root.join(".gitattributes"), "asset filter=lfs -text\n").unwrap();
    fs::write(root.join("asset"), "original\n").unwrap();
    commit(root, "LFS pointer");
    let pointer = git::git(root, &["show", "HEAD:asset"]).unwrap();
    assert!(pointer.starts_with(b"version https://git-lfs.github.com/spec/v1\n"));
    fs::File::open(root.join("asset"))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(local_review(root, (0, 0)).files.is_empty());
    fs::write(root.join("asset"), "modified\n").unwrap();
    let review = local_review(root, (1, 3));
    assert_eq!(
        git::snapshot(review.source_root(), &review.head, Path::new("asset")).unwrap(),
        b"modified\n"
    );
    fs::write(root.join("asset"), pointer).unwrap();
    assert!(local_review(root, (0, 0)).files.is_empty());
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
fn multiple_worktrees_use_the_open_checkout_or_require_a_choice(app: &mut gpui::TestAppContext) {
    use crate::agent::Intent;
    let repo = panels::comparison(1);
    let linked = tempfile::tempdir().unwrap();
    let third = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(
        root,
        &[
            "worktree",
            "add",
            "--force",
            "-q",
            linked.path().to_str().unwrap(),
            "topic",
        ],
    );
    run(
        root,
        &[
            "worktree",
            "add",
            "-q",
            third.path().to_str().unwrap(),
            "main",
        ],
    );
    fs::write(root.join("local"), "primary\n").unwrap();
    fs::write(linked.path().join("local"), "linked\nedit\n").unwrap();
    let compare = |source_rev, target_rev| Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "topic".into(),
        source_rev,
        target_rev,
    };
    let pick = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let point = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
    };
    for (checkout, text) in [(&repo, "primary\n"), (&linked, "linked\nedit\n")] {
        let (_data, view, cx) = open_view(checkout, app);
        let send = |cx: &mut gpui::VisualTestContext, intent| {
            automation::request(cx, &view, checkout.path(), intent)
        };
        assert_eq!(send(cx, compare(None, None))["status"], "ready");
        pick(cx, "Source commit");
        cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            let row = picker.worktree_row().unwrap();
            assert_eq!(
                picker.line_counts(row),
                Some(Some((text.lines().count(), 0)))
            );
        });
        cx.simulate_keystrokes("escape");
        for (source, target) in [(working(), None), (None, working())] {
            let source_side = source.is_some();
            assert_eq!(send(cx, compare(source, target))["status"], "ready");
            cx.update(|_, cx| {
                let review = &view.read(cx).review;
                let rev = if source_side {
                    &review.head
                } else {
                    &review.base
                };
                assert_eq!(
                    git::snapshot(review.object_root(), rev, Path::new("local")).unwrap(),
                    text.as_bytes()
                );
            });
        }
    }

    let (_data, view, cx) = open_view(&third, app);
    let send = |cx: &mut gpui::VisualTestContext, intent| {
        automation::request(cx, &view, third.path(), intent)
    };
    let mounted = send(cx, compare(None, None));
    assert_eq!(mounted["status"], "ready");
    for (picker_id, request) in [
        ("Source commit", compare(working(), None)),
        ("Target commit", compare(None, working())),
    ] {
        pick(cx, picker_id);
        cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            assert!(picker.worktree_row().is_none());
            assert!(!picker.commits.is_empty());
            assert!(
                picker
                    .history_message
                    .as_deref()
                    .unwrap()
                    .contains("Open the intended checkout")
            );
        });
        cx.simulate_keystrokes("escape");
        let failure = send(cx, request);
        assert_eq!(failure["error"]["code"], "load_failed", "{failure}");
        assert!(
            failure["error"]["message"]
                .as_str()
                .unwrap()
                .contains("ziff -C")
        );
        assert_eq!(send(cx, Intent::Status), mounted);
    }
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
        assert_eq!(picker.line_counts(picker.results[0]), Some(Some((0, 0))));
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
    cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(picker.line_counts(picker.results[0]), Some(Some((1, 0))));
    });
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
        assert_eq!(picker.line_counts(picker.results[0]), Some(Some((1, 0))));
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
fn worktree_counts_follow_edits_without_invalidating_commit_counts(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let counts = |cx: &mut gpui::VisualTestContext| {
        let pos = cx.debug_bounds("Source commit").unwrap().center();
        cx.simulate_click(pos, Default::default());
        cx.run_until_parked();
        let bounds = cx.debug_bounds("Uncommitted counts").unwrap();
        let row = cx.debug_bounds("worktree-1").unwrap();
        assert!(bounds.size.width > gpui::px(0.) && bounds.right() <= row.right());
        let result = cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            let id = picker.worktree_row().unwrap();
            assert!(!picker.counts.contains_key(&id));
            assert_eq!(picker.line_counts(0), Some(Some((50, 1))));
            picker.line_counts(id).unwrap().unwrap()
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        result
    };
    assert_eq!(counts(cx), (0, 0));
    fs::write(root.join("file00.txt"), "first\nsecond\n").unwrap();
    run(root, &["add", "file00.txt"]);
    fs::write(root.join("file00.txt"), "first\nsecond\nthird\n").unwrap();
    fs::write(root.join("new.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("binary"), b"a\0b\n").unwrap();
    assert_eq!(counts(cx), (3, 48));
    fs::write(root.join("new.txt"), "one\n").unwrap();
    assert_eq!(counts(cx), (2, 48));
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
