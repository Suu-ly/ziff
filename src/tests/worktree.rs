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
    assert_eq!(
        editor.resolve().unwrap(),
        root.join(path).canonicalize().unwrap()
    );
    fs::write(root.join(path), "keep\n40\n").unwrap();
    assert_eq!(
        editor.destination().unwrap(),
        crate::editor::Destination::ConfirmLocal(root.join(path).canonicalize().unwrap())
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
        assert_eq!(Some(picker.results[1]), picker.actions.latest);
        assert_eq!(picker.results[2], 0);
        assert_eq!(picker.selected, 1);
        assert_eq!(picker.line_counts(picker.results[0]), Some(Some((0, 0))));
        v.review.target.clone()
    });
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.picker.as_mut().unwrap().worktree = Some(crate::navigation::WorktreeRow::Loading {
                owner: Default::default(),
                cached: None,
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    advance_animation(cx, 150);
    panels::assert_count_skeleton(cx, "Uncommitted counts");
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
        assert_eq!(Some(picker.results[1]), picker.actions.latest);
        assert_eq!(picker.results[2], 0);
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
    use crate::navigation::{PickerKind, RefSide, WorktreeRow};

    let repo = panels::comparison(1);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let counts = |cx: &mut gpui::VisualTestContext, previous| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx);
                if let Some(previous) = previous {
                    let picker = v.picker.as_ref().unwrap();
                    let id = picker.worktree_row().unwrap();
                    assert!(matches!(picker.worktree, Some(WorktreeRow::Pending { .. })));
                    assert_eq!(picker.line_counts(id), Some(Some(previous)));
                    v.load_visible_counts(0..1, cx);
                    let picker = v.picker.as_ref().unwrap();
                    assert!(matches!(picker.worktree, Some(WorktreeRow::Loading { .. })));
                    assert_eq!(picker.line_counts(id), Some(Some(previous)));
                }
            });
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("Uncommitted counts").unwrap();
        let row = cx.debug_bounds("worktree-1").unwrap();
        assert!(bounds.size.width > gpui::px(0.) && bounds.right() <= row.right());
        let result = cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            let id = picker.worktree_row().unwrap();
            assert!(matches!(picker.worktree, Some(WorktreeRow::Ready(_))));
            assert!(!picker.counts.contains_key(&id));
            assert_eq!(picker.line_counts(0), Some(Some((50, 1))));
            picker.line_counts(id).unwrap().unwrap()
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        result
    };
    assert_eq!(counts(cx, None), (0, 0));
    fs::write(root.join("file00.txt"), "first\nsecond\n").unwrap();
    run(root, &["add", "file00.txt"]);
    fs::write(root.join("file00.txt"), "first\nsecond\nthird\n").unwrap();
    fs::write(root.join("new.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("binary"), b"a\0b\n").unwrap();
    assert_eq!(counts(cx, Some((0, 0))), (3, 48));
    fs::write(root.join("new.txt"), "one\n").unwrap();
    assert_eq!(counts(cx, Some((3, 48))), (2, 48));
}

#[gpui::test]
fn cached_counts_do_not_follow_a_branch_to_another_checkout(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};

    let repo = panels::comparison(1);
    let root = repo.path();
    let linked = tempfile::tempdir().unwrap();
    fs::write(root.join("local.txt"), "original\n").unwrap();
    let (_data, view, cx) = open_view(&repo, cx);
    groups::click(cx, "Source commit");
    let counts =
        |picker: &crate::navigation::FilePicker| picker.line_counts(picker.worktree_row().unwrap());
    cx.update(|_, cx| {
        assert_eq!(
            counts(view.read(cx).picker.as_ref().unwrap()),
            Some(Some((1, 0)))
        );
    });
    cx.simulate_keystrokes("escape");
    run(root, &["switch", "-q", "main"]);
    run(
        root,
        &[
            "worktree",
            "add",
            "-q",
            linked.path().to_str().unwrap(),
            "topic",
        ],
    );
    fs::write(linked.path().join("local.txt"), "linked\ncheckout\n").unwrap();
    groups::click(cx, "Refresh");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx);
            assert_eq!(counts(v.picker.as_ref().unwrap()), None);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            counts(view.read(cx).picker.as_ref().unwrap()),
            Some(Some((2, 0)))
        );
    });
}

#[gpui::test]
fn line_blame_shares_the_diff_corner_with_the_worktree_and_forwards_scrolling(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::px;
    let repo = panels::comparison(2);
    let linked = tempfile::Builder::new()
        .prefix("review-worktree-with-a-long-descriptive-feature-name-")
        .tempdir()
        .unwrap();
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
    assert!(pill.size.width > px(368.), "{pill:?}");
    hover_blame(cx, "Diff attribution", 1.);
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: pill.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-100.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).document_scroll().logical_scroll_top().item_ix > 0));
}

#[gpui::test]
fn file_picker_dismisses_pending_and_visible_blame_cards(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    for elapsed in [300, 650] {
        let (_data, view, cx) = open_view(&repo, cx);
        cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
        cx.run_until_parked();
        let label = cx.debug_bounds("Line blame").unwrap();
        cx.simulate_mouse_move(label.center(), None, Default::default());
        advance_animation(cx, elapsed);
        let button = cx.debug_bounds("Blame SHA");
        assert_eq!(button.is_some(), elapsed >= 500);

        cx.simulate_keystrokes("cmd-p");
        advance_animation(cx, 500);
        advance_animation(cx, 150);
        assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
        if let Some(button) = button {
            // Old debug bounds can survive the frame. Verify the actual click target.
            cx.update(|_, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()))
            });
            cx.simulate_mouse_move(button.center(), None, Default::default());
            cx.simulate_click(button.center(), Default::default());
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
                "keep"
            );
            assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
        } else {
            assert!(cx.debug_bounds("Blame SHA").is_none());
        }
    }
}

#[gpui::test]
fn blame_tooltip_prefetches_the_message_halfway_through_a_sustained_hover(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "changed\n").unwrap();
    let body = "Include diagnostics\nAdd a test\n\n    More details.";
    commit(repo.path(), &format!("Update the selected line\n{body}"));
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let details = cx.update(|_, cx| view.read(cx).blame.as_ref().unwrap().details.clone());
    let label = cx.debug_bounds("Line blame").unwrap();

    cx.simulate_mouse_move(label.center(), None, Default::default());
    advance_animation(cx, 249);
    cx.simulate_event(gpui::MouseExitEvent::default());
    advance_animation(cx, 500);
    assert!(details.needs_body());
    assert!(cx.debug_bounds("Hover tooltip").is_none());

    cx.simulate_mouse_move(label.center(), None, Default::default());
    advance_animation(cx, 249);
    assert!(details.needs_body());
    advance_animation(cx, 1);
    assert_eq!(details.subject, "Update the selected line");
    assert_eq!(details.body(), Some(body));
    assert_eq!(cx.debug_bounds("Line blame"), Some(label));
    advance_animation(cx, 249);
    assert!(cx.debug_bounds("Hover tooltip").is_none());
    advance_animation(cx, 1);
    assert!(cx.debug_bounds("Blame message").is_some());
    assert!(cx.debug_bounds("Blame message skeleton").is_none());
}

#[gpui::test]
fn blame_tooltip_reserves_two_lines_while_an_instant_hover_loads_the_message(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::px;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let find = cx.debug_bounds("Open Find").unwrap();
    cx.simulate_mouse_move(find.center(), None, Default::default());
    advance_animation(cx, 500);

    // Switching from another tooltip draws the first frame before the read.
    // GPUI retains debug bounds on its two alternating frame buffers.
    let label = cx.debug_bounds("Line blame").unwrap();
    cx.simulate_mouse_move(label.center(), None, Default::default());
    let skeleton = cx
        .debug_bounds("Blame message skeleton")
        .unwrap_or_else(|| {
            advance_animation(cx, 16);
            cx.debug_bounds("Blame message skeleton").unwrap()
        });
    let details = cx.debug_bounds("Blame details").unwrap();
    assert_eq!(skeleton.size.height, px(36.));
    assert_eq!(details.top() - skeleton.bottom(), px(12.));

    // This commit has only a subject. No placeholder space remains.
    assert_eq!(
        details.top() - cx.debug_bounds("Blame subject").unwrap().bottom(),
        px(12.)
    );
}

#[gpui::test]
fn blame_tooltip_only_shows_a_commit_id_for_committed_lines(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "local\nsecond\n").unwrap();
    let (_data, view, cx) = open_view(&repo, cx);
    let source = cx.debug_bounds("Source commit").unwrap();
    cx.simulate_click(source.center(), Default::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();

    // GPUI retains old debug bounds, so check for an absent SHA before showing one.
    for (line, committed) in [(1, false), (2, true)] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, line, cx)));
        cx.run_until_parked();
        let label = cx.debug_bounds("Line blame").unwrap();
        cx.simulate_mouse_move(label.center(), None, Default::default());
        cx.run_until_parked();
        advance_animation(cx, 500);
        advance_animation(cx, 150);
        let card = cx.debug_bounds("Hover tooltip").unwrap();
        let subject = cx.debug_bounds("Blame subject").unwrap();
        let details = cx.debug_bounds("Blame details");
        let sha = cx.debug_bounds("Blame SHA");
        assert!(card.bottom() < label.top());
        assert_eq!(details.is_some(), committed);
        assert_eq!(cx.debug_bounds("Blame author icon").is_some(), committed);
        assert_eq!(sha.is_some(), committed);
        if let Some(sha) = sha {
            let details = details.unwrap();
            assert!(details.right() < sha.left());
            assert!((details.bottom() - sha.bottom() + gpui::px(2.)).abs() <= gpui::px(1.));
            assert!((details.top() - subject.bottom() - gpui::px(12.)).abs() <= gpui::px(1.));
        } else {
            assert!(subject.bottom() < cx.debug_bounds("Blame message").unwrap().top());
        }
        cx.simulate_event(gpui::MouseExitEvent::default());
    }
}

fn hover_blame(
    cx: &mut gpui::VisualTestContext,
    trigger: &'static str,
    zoom: f32,
) -> gpui::Bounds<gpui::Pixels> {
    use gpui::px;
    let label = cx.debug_bounds("Line blame").unwrap();
    cx.simulate_mouse_move(label.center(), None, Default::default());
    advance_animation(cx, 500);
    let aligned = |cx: &mut gpui::VisualTestContext| {
        let pill = cx.debug_bounds(trigger).unwrap();
        let card = cx
            .debug_bounds("Hover tooltip")
            .unwrap_or_else(|| panic!("No tooltip for label {label:?}"));
        assert!(card.size.width >= pill.size.width, "{card:?} vs {pill:?}");
        assert!(
            (card.right() - pill.right()).abs() <= px(1.),
            "{card:?} vs {pill:?}"
        );
        assert!(
            (pill.top() - card.bottom() - px(4. * zoom)).abs() <= px(1.),
            "{card:?} vs {pill:?}"
        );
        (card, pill)
    };
    aligned(cx);
    advance_animation(cx, 150);
    let (card, pill) = aligned(cx);
    let bridge = gpui::point(label.center().x, (pill.top() + card.bottom()) * 0.5);
    cx.simulate_mouse_move(bridge, None, Default::default());
    cx.simulate_mouse_move(card.center(), None, Default::default());
    cx.run_until_parked();
    card
}

#[gpui::test]
fn blame_tooltip_keeps_final_line_breaks_throughout_entry(cx: &mut gpui::TestAppContext) {
    use gpui::px;
    let repo = panels::comparison(1);
    let root = repo.path();
    run(
        root,
        &[
            "config",
            "user.name",
            "Alexandra María Fernández de la Cruz Villanueva-Santiago de los Santos",
        ],
    );
    fs::write(root.join("file00.txt"), "changed\n").unwrap();
    // A wide pill limits how far the card can shrink. Include lines near
    // the wrapping threshold where measuring at 97% changes the line count.
    let body = (28..=72)
        .map(|n| "x ".repeat(n))
        .collect::<Vec<_>>()
        .join("\n");
    commit(
        root,
        &format!(
            "Restore the active tab and the scroll position when returning to the previous workspace\n\n{body}"
        ),
    );
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let label = cx.debug_bounds("Line blame").unwrap();
    cx.simulate_mouse_move(label.center(), None, Default::default());
    advance_animation(cx, 500);
    let pill = cx.debug_bounds("Diff attribution").unwrap();
    assert!(pill.size.width > px(368.), "{pill:?}");
    let selectors = [
        "Blame message",
        "Blame subject",
        "Blame details",
        "Blame author icon",
        "Blame SHA",
    ];
    let frames = [0, 25, 50, 75].map(|delta| {
        advance_animation(cx, delta);
        selectors.map(|name| cx.debug_bounds(name).unwrap())
    });
    let settled = frames[3];
    for (frame, ms) in frames.into_iter().zip([0, 25, 75, 150]) {
        let scale =
            0.97 + 0.03 * crate::motion::entrance_progress(std::time::Duration::from_millis(ms));
        for ((name, actual), expected) in selectors.into_iter().zip(frame).zip(settled) {
            assert!(
                (actual.size.height - expected.size.height * scale).abs() <= px(1.),
                "{name} at {ms}ms: {actual:?} vs {expected:?}"
            );
        }
    }
}

#[gpui::test]
fn blame_tooltip_copies_full_sha_and_flashes_or_replaces_the_success(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{px, size};
    let repo = panels::comparison(1);
    let root = repo.path();
    run(
        root,
        &[
            "config",
            "user.name",
            "Alexandra María Fernández de la Cruz Villanueva-Santiago",
        ],
    );
    fs::write(root.join("file00.txt"), "new line\nsecond\n").unwrap();
    let body =
        "Restore the active tab and its scroll position when you return to File view from a diff.";
    commit(
        root,
        &format!("Keep file tabs open when switching views\n\n{body}"),
    );
    let (_data, view, cx) = open_view(&repo, cx);
    let copy = |cx: &mut gpui::VisualTestContext, expected: &str| {
        let sha = cx.debug_bounds("Blame SHA").unwrap().center();
        cx.simulate_mouse_move(sha, None, Default::default());
        cx.run_until_parked();
        cx.simulate_click(sha, Default::default());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some(expected)
        );
    };
    for (line, rev) in [(1, "HEAD"), (2, "HEAD^")] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, line, cx)));
        cx.run_until_parked();
        let card = hover_blame(cx, "Diff attribution", 1.);
        assert!(!crate::interface::blame_footer_edge(cx).scrolled());
        let expected = revision_id(root, rev);
        let icon = cx.debug_bounds("Blame author icon").unwrap();
        let author = cx.debug_bounds("Blame author").unwrap();
        let date = cx.debug_bounds("Blame date").unwrap();
        let sha = cx.debug_bounds("Blame SHA").unwrap();
        assert_eq!(icon.size, size(px(12.), px(12.)));
        assert_eq!(icon.left(), card.left() + px(16.));
        assert_eq!(icon.center().y, author.top() + px(9.));
        assert_eq!(author.left() - icon.right(), px(4.));
        assert!(author.right().max(date.right()) <= sha.left() - px(8.));
        if line == 1 {
            assert_eq!(date.left(), author.left());
            assert_eq!(date.top(), author.bottom());
            cx.update(|_, cx| {
                assert_eq!(
                    view.read(cx).blame.as_ref().unwrap().details.body(),
                    Some(body)
                )
            });
            let title = cx.debug_bounds("Blame subject").unwrap();
            let message = cx.debug_bounds("Blame message").unwrap();
            let details = cx.debug_bounds("Blame details").unwrap();
            assert!(details.size.height > gpui::px(18.), "{details:?}");
            assert!(message.size.height > gpui::px(18.), "{message:?}");
            for (actual, expected) in [
                (title.left() - card.left(), 16.),
                (title.top() - card.top(), 16.),
                (message.top() - title.bottom(), 4.),
                (details.top() - message.bottom(), 12.),
                (card.bottom() - details.bottom(), 16.),
                (card.right() - sha.right(), 12.),
                (sha.bottom() - details.bottom(), 2.),
            ] {
                assert!(
                    (actual - gpui::px(expected)).abs() <= gpui::px(1.),
                    "{actual:?} vs {expected} in {card:?} {title:?} {message:?} {details:?} {sha:?}"
                );
            }
        } else {
            assert_eq!(date.top(), author.top());
            assert_eq!(date.left() - author.right(), px(4.));
        }
        copy(cx, &expected);
        assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [line]);
        assert!(toast_flashes(&view, cx).is_empty());
        advance_animation(cx, 200);
        copy(cx, &expected);
        advance_animation(cx, 54);
        assert_eq!(toast_flashes(&view, cx), [(line, 1.)]);
        cx.simulate_event(gpui::MouseExitEvent::default());
    }
}

#[gpui::test]
fn blame_tooltip_tracks_the_visible_edge_of_a_clipped_pill(cx: &mut gpui::TestAppContext) {
    use gpui::{px, size};
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-= cmd-= cmd-= cmd-= cmd-= cmd-=");
    cx.simulate_resize(size(px(1220.), px(820.)));
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let viewport = cx.debug_bounds("Document viewport").unwrap();
    let pill = cx.debug_bounds("Diff attribution").unwrap();
    assert!(pill.right() > viewport.right(), "{pill:?} vs {viewport:?}");
    let visible = pill.intersect(&viewport);
    assert!(!visible.is_empty());
    cx.simulate_mouse_move(visible.center(), None, Default::default());
    advance_animation(cx, 500);
    advance_animation(cx, 150);
    let card = cx.debug_bounds("Hover tooltip").unwrap();
    assert!(
        (card.right() - visible.right()).abs() <= px(1.),
        "{card:?} vs {visible:?}"
    );
    assert!(card.size.width >= visible.size.width);
}

#[gpui::test]
fn file_blame_tooltip_scrolls_long_messages_above_the_footer_at_double_zoom(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{point, px, size};
    let repo = panels::comparison(1);
    let root = repo.path();
    fs::write(root.join("file00.txt"), "selected line\n").unwrap();
    commit(
        root,
        &format!(
            "Preserve the selected line across workspaces\n\n{}",
            "Details about the change.\n".repeat(50)
        ),
    );
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, WORKSPACE_MS);
    cx.simulate_keystrokes("cmd-b cmd-= cmd-= cmd-= cmd-= cmd-= cmd-=");
    cx.update(|_, cx| view.update(cx, |v, _| v.sidebar_slide.finish()));
    advance_animation(cx, 300);
    cx.simulate_resize(size(px(640.), px(820.)));
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |v, cx| v.blame_line(0, Side::Source, 1, cx)));
    cx.run_until_parked();
    let card = hover_blame(cx, "File attribution", 2.);
    let edge = crate::interface::blame_footer_edge(cx);
    assert!(edge.scrolled());
    let viewport = cx.debug_bounds("Blame viewport").unwrap();
    let footer = cx.debug_bounds("Blame footer").unwrap();
    let details = cx.debug_bounds("Blame details").unwrap();
    let icon = cx.debug_bounds("Blame author icon").unwrap();
    assert_eq!(icon.size, size(px(24.), px(24.)));
    assert_eq!(icon.center().y, details.top() + px(18.));
    assert_eq!(
        cx.debug_bounds("Blame author").unwrap().left() - icon.right(),
        px(8.)
    );
    assert_eq!(viewport.top(), card.top());
    assert_eq!(viewport.left(), card.left());
    assert_eq!(viewport.right(), card.right());
    assert_eq!(footer.top(), viewport.bottom());
    assert_eq!(footer.left(), card.left());
    assert_eq!(footer.right(), card.right());
    assert!((details.top() - viewport.bottom() - px(24.)).abs() <= px(1.));
    let sha = cx.debug_bounds("Blame SHA").unwrap();
    let subject = cx.debug_bounds("Blame subject").unwrap();
    let message = cx.debug_bounds("Blame message").unwrap();
    assert!(
        card.left() >= px(0.) && card.right() <= px(640.) && card.top() >= px(0.),
        "{card:?}"
    );
    assert!((subject.left() - card.left() - px(32.)).abs() <= px(1.));
    assert!(subject.size.height > px(42.), "{subject:?}");
    assert!(message.size.height > card.size.height);
    assert!(sha.bottom() < card.bottom() && sha.right() < card.right());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: card.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100.))),
        ..Default::default()
    });
    advance_animation(cx, 16);
    assert!(cx.debug_bounds("Blame message").unwrap().top() < message.top());
    assert!(cx.debug_bounds("Blame subject").unwrap().top() < card.top());
    assert_eq!(cx.debug_bounds("Blame viewport"), Some(viewport));
    assert!(edge.scrolled());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: card.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -message.size.height)),
        ..Default::default()
    });
    advance_animation(cx, 16);
    let end = cx.debug_bounds("Blame message").unwrap().bottom();
    assert!(!edge.scrolled());
    assert!(
        (end - viewport.bottom()).abs() <= px(1.),
        "{end:?} vs {viewport:?}"
    );
    assert_eq!(cx.debug_bounds("Blame details"), Some(details));
    assert_eq!(cx.debug_bounds("Blame SHA"), Some(sha));
    cx.simulate_click(sha.center(), Default::default());
    let expected = revision_id(root, "HEAD");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some(expected)
    );
}
