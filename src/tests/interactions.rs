use super::*;
use crate::navigation::{PickerKind, RefSide};
use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, VisualTestContext, point, px, size};

pub(super) fn click_count(
    cx: &mut VisualTestContext,
    position: gpui::Point<gpui::Pixels>,
    click_count: usize,
) {
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count,
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn titlebar_drags_only_from_the_header_background(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let requests =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).titlebar.drag_requests);
    for width in [1220., 650., 380.] {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
        let source = cx.debug_bounds("Source").unwrap();
        let refresh = cx.debug_bounds("Refresh").unwrap();
        let settings = cx.debug_bounds("Settings").unwrap();
        let counts = cx.debug_bounds("Line counts").unwrap();
        for at in [
            point(source.center().x, source.top() - px(2.)),
            point(source.left() - px(4.), source.center().y),
            point(refresh.right() + px(16.), refresh.center().y),
            point(settings.right() + px(4.), settings.center().y),
            point(counts.right() + px(4.), counts.center().y),
        ] {
            let before = requests(cx);
            cx.simulate_click(at, Default::default());
            assert_eq!(requests(cx), before + 1, "width {width}, point {at:?}");
        }
        for control in [
            "Hide file sidebar (⌘B)",
            "Source",
            "Source commit",
            "Target",
            "Target commit",
            "Refresh",
            "Line counts",
            "Notes",
            "Settings",
        ] {
            let at = cx.debug_bounds(control).expect(control).center();
            let before = requests(cx);
            cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
            assert_eq!(requests(cx), before, "width {width}, control {control}");
            // Release outside the control to avoid opening its panel or picker.
            cx.simulate_mouse_up(point(px(2.), px(2.)), MouseButton::Left, Default::default());
        }
    }
}

#[gpui::test]
fn preview_tabs_promote_in_place_and_close_to_empty_file_view(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(4);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let click = |cx: &mut VisualTestContext, id: &'static str, count| {
        let at = cx.debug_bounds(id).expect(id).center();
        click_count(cx, at, count);
    };
    click(cx, "tracked-0", 1);
    let first = cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.preview_tab, Some(files.tabs[0].id));
        assert!(view.read(cx).file_tabs.read(cx).label_is_italic(0));
        files.tabs[0].id
    });
    click(cx, "tracked-1", 1);
    let second = cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 1);
        assert!(v.files.tab_index(first).is_none());
        v.files.preview_tab.unwrap()
    });
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).files.preview_tab),
        Some(second)
    );
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled && v.files.tabs.is_empty());
        assert!(v.files.preview_tab.is_none());
    });
    cx.simulate_keystrokes("cmd-w");
    advance_animation(cx, WORKSPACE_MS);
    assert!(!cx.update(|_, cx| view.read(cx).files.enabled));
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    assert!(cx.update(|_, cx| view.read(cx).files.tab().is_none()));
    click(cx, "tracked-0", 1);
    click(cx, "code-0-8-source", 3);
    let (original, document) = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let Some(crate::snapshot::Document::Text(file, _)) = &v.files.tab().unwrap().document
            else {
                panic!("Expected a loaded preview")
            };
            v.document_scroll().scroll_to(gpui::ListOffset {
                item_ix: 6,
                offset_in_item: px(0.),
            });
            cx.notify();
            (v.files.preview_tab.unwrap(), file.clone())
        })
    });
    cx.run_until_parked();
    click(cx, "tracked-0", 2);
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.focus.is_focused(w));
        assert_eq!(v.files.tab().unwrap().id, original);
        assert!(std::ptr::eq(document.as_ref(), v.files.text().unwrap()));
        assert_eq!(v.document_scroll().logical_scroll_top().item_ix, 6);
        assert_eq!(v.selected_code().as_deref(), Some("first\n"));
        assert!(!v.file_tabs.read(cx).label_is_italic(0));
        assert!(v.files.preview_tab.is_none());
    });
    click(cx, "tracked-1", 1);
    click(cx, "tracked-0", 1);
    click(cx, "tracked-2", 1);
    let at = cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        assert_eq!(v.files.tabs[0].id, original);
        assert_eq!(v.files.tabs[1].path, Path::new("file02.txt"));
        let scroll = &v.file_tabs.read(cx).scroll;
        scroll.bounds_for_item(1).unwrap().center() + scroll.offset()
    });
    click_count(cx, at, 1);
    click_count(cx, at, 2);
    assert!(cx.update(|_, cx| view.read(cx).files.preview_tab.is_none()));
    click(cx, "tracked-3", 1);
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("file03");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 3);
        assert!(v.files.preview_tab.is_none());
    });
    cx.simulate_keystrokes("cmd-w cmd-w cmd-w");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.enabled && view.read(cx).files.tabs.is_empty()));
    cx.simulate_keystrokes("cmd-w");
    assert!(!cx.update(|_, cx| view.read(cx).files.enabled));
}

#[gpui::test]
fn reopen_restores_selection_and_position_without_replacing_preview(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(4);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let click = |cx: &mut VisualTestContext, id: &'static str, count| {
        let at = cx.debug_bounds(id).expect(id).center();
        click_count(cx, at, count);
    };
    click(cx, "tracked-0", 2);
    click(cx, "code-0-8-source", 3);
    let first = cx.update(|_, cx| {
        let file = view.read(cx).files.tab().unwrap();
        file.scroll.scroll_to(gpui::ListOffset {
            item_ix: 6,
            offset_in_item: px(3.),
        });
        file.id
    });
    click(cx, "tracked-1", 1);
    let preview = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.close_file_tab(0, w, cx);
            v.files.preview_tab.unwrap()
        })
    });
    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.active, Some(0));
        assert_eq!(v.files.preview_tab, Some(preview));
        assert_eq!(v.files.tab_index(preview), Some(1));
        assert_ne!(v.files.tabs[0].id, first);
        assert_eq!(v.selected_code().as_deref(), Some("first\n"));
        let top = v.document_scroll().logical_scroll_top();
        assert_eq!(top.item_ix, 6);
        assert_eq!(top.offset_in_item, px(3.));
    });
    cx.simulate_keystrokes("cmd-w cmd-w");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
    cx.simulate_keystrokes("cmd-p cmd-shift-t");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
    cx.simulate_keystrokes("escape cmd-shift-t");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tab().unwrap().path, Path::new("file01.txt"));
        assert!(files.preview_tab.is_none());
    });
    cx.simulate_keystrokes("cmd-shift-t cmd-shift-t");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        assert_eq!(v.files.tab().unwrap().path, Path::new("file00.txt"));
        assert_eq!(v.selected_code().as_deref(), Some("first\n"));
    });
}

#[gpui::test]
fn picker_messages_share_the_input_origin(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(510.), px(720.)));
    for (kind, files, step) in [
        (PickerKind::Branch(RefSide::Target), false, -1),
        (PickerKind::Commit(RefSide::Source), false, 0),
        (PickerKind::Files, false, 1),
        (PickerKind::Files, true, 1),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(step, w, cx);
                v.switch_view(files, w, cx);
                if kind == PickerKind::Files {
                    v.open_picker(w, cx)
                } else {
                    v.pick_revision(kind, w, cx)
                }
            })
        });
        advance_animation(cx, WORKSPACE_MS);
        let x = cx.debug_bounds("Picker placeholder").unwrap().left();
        cx.simulate_input("no-candidate-for-this-query");
        cx.run_until_parked();
        let message = cx.debug_bounds("Picker message").expect("empty state");
        let field = cx.debug_bounds("Picker search").unwrap();
        assert!((message.top() - field.bottom()).abs() <= px(1.));
        assert!(
            (message.left() - x).abs() <= px(1.),
            "{kind:?} at {x:?} vs {message:?}"
        );
        if files || matches!(kind, PickerKind::Branch(_)) {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    if files {
                        v.sidebar_snapshot_mut().listing = true;
                    } else {
                        v.picker.as_mut().unwrap().discovering =
                            Some(crate::navigation::BranchDiscovery::Loading);
                    }
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let loading = cx.debug_bounds("Picker message").expect("loading message");
            assert!((loading.left() - x).abs() <= px(1.));
        }
        if kind != PickerKind::Files {
            let icon = cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    let picker = v.picker.as_mut().unwrap();
                    cx.notify();
                    if matches!(kind, PickerKind::Branch(_)) {
                        picker.branch_warning = Some("Remote unavailable".into());
                        "Warning icon"
                    } else {
                        picker.commits = Default::default();
                        picker.history_message = Some("Could not load history".into());
                        "Error icon"
                    }
                })
            });
            cx.run_until_parked();
            let notice = cx.debug_bounds(icon).unwrap();
            let text = if matches!(kind, PickerKind::Branch(_)) {
                "Warning text"
            } else {
                "Error text"
            };
            assert!((cx.debug_bounds(text).unwrap().top() - field.bottom()).abs() <= px(1.));
            assert!(
                (notice.left() - x).abs() <= px(1.),
                "{kind:?} at {x:?} vs {notice:?}"
            );
        }
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

fn remote_fixture() -> (tempfile::TempDir, tempfile::TempDir) {
    let upstream = panels::comparison(1);
    let local = tempfile::tempdir().unwrap();
    let path = upstream.path().to_str().unwrap();
    run(
        local.path(),
        &["clone", "-q", "--single-branch", "-b", "main", path, "."],
    );
    run(upstream.path(), &["branch", "team/published", "topic"]);
    run(upstream.path(), &["branch", "team/other", "topic"]);
    (upstream, local)
}

#[test]
fn latest_respects_mappings_and_falls_back_for_unmapped_tracking_refs() {
    use git::TrackingRef::Existing;
    let (upstream, local) = remote_fixture();
    let origin = upstream.path();
    let root = local.path();
    let mapped = "refs/remotes/origin/topic";
    let unmapped = "refs/remotes/origin/team/other";
    let original = revision_id(root, "main");
    run(origin, &["branch", "release/topic", "main"]);
    run(
        root,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/release/*:refs/remotes/origin/*",
        ],
    );
    run(root, &["fetch", "-q", "origin"]);
    run(root, &["update-ref", unmapped, &original]);
    run(origin, &["commit", "--allow-empty", "-qm", "move topic"]);
    run(origin, &["branch", "-f", "release/topic", "team/published"]);
    let op = crate::operation::Operation::default();
    op.fetch_latest(root, [Existing(mapped)]).unwrap();
    assert_eq!(
        revision_id(root, mapped),
        revision_id(origin, "release/topic")
    );
    assert_ne!(revision_id(root, mapped), revision_id(origin, "topic"));

    // An exact mapping no longer covers team/other. Its same-name fallback remains usable.
    run(
        root,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/release/topic:refs/remotes/origin/topic",
        ],
    );
    op.fetch_latest(root, [Existing(mapped), Existing(unmapped)])
        .unwrap();
    assert_eq!(
        revision_id(root, unmapped),
        revision_id(origin, "team/other")
    );
    assert_eq!(
        revision_id(root, mapped),
        revision_id(origin, "release/topic")
    );
    assert_eq!(revision_id(root, "HEAD"), original);
    assert_eq!(revision_id(root, "origin/main"), original);
}

#[test]
fn cached_tracking_tip_requires_the_same_remote_and_mapping() {
    use git::TrackingRef::{Cached, Existing};
    let (upstream, local) = remote_fixture();
    let root = local.path();
    let main = "refs/remotes/origin/main";
    let mut op = crate::operation::Operation::default();
    let initial = op.fetch_latest(root, [Existing(main)]).unwrap();
    let progress = op.track();
    assert!(
        op.fetch_latest(root, [Cached(&initial[0])])
            .unwrap()
            .is_empty()
    );
    assert!(progress.is_empty());

    run(
        root,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/topic:refs/remotes/origin/main",
        ],
    );
    let mapped = op.fetch_latest(root, [Cached(&initial[0])]).unwrap();
    assert_eq!(progress.try_recv().unwrap(), "Fetching remote branches…");
    assert_eq!(
        revision_id(root, main),
        revision_id(upstream.path(), "topic")
    );

    let other = panels::comparison(1);
    run(
        other.path(),
        &["commit", "--allow-empty", "-qm", "new upstream"],
    );
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            other.path().to_str().unwrap(),
        ],
    );
    op.fetch_latest(root, [Cached(&mapped[0])]).unwrap();
    assert_eq!(revision_id(root, main), revision_id(other.path(), "topic"));
}

#[test]
fn latest_protects_a_discovered_destination_claimed_by_another_remote() {
    let (upstream, local) = remote_fixture();
    let root = local.path();
    let discovery = git::discover_branches(root, &[]).unwrap();
    let selected = discovery
        .heads
        .iter()
        .find(|b| b.name == "origin/topic")
        .unwrap();
    run(
        root,
        &["remote", "add", "team", upstream.path().to_str().unwrap()],
    );
    run(
        root,
        &[
            "config",
            "remote.team.fetch",
            "+refs/heads/main:refs/remotes/origin/topic",
        ],
    );
    let before = git::git(root, &["show-ref"]).unwrap();
    let op = crate::operation::Operation::default();
    let discovered = git::TrackingRef::Discovered(selected.fetch.as_ref().unwrap());
    let error = op.fetch_latest(root, [discovered]).unwrap_err();
    assert!(error.to_string().contains("origin/topic"));
    assert_eq!(git::git(root, &["show-ref"]).unwrap(), before);

    // Once tracked, the configured source belongs to team despite the local prefix.
    run(root, &["fetch", "-q", "team"]);
    run(upstream.path(), &["branch", "-f", "main", "topic"]);
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            root.join("offline").to_str().unwrap(),
        ],
    );
    op.fetch_latest(root, [git::TrackingRef::Existing(&selected.full)])
        .unwrap();
    assert_eq!(
        revision_id(root, &selected.full),
        revision_id(upstream.path(), "main")
    );
}

#[test]
fn latest_rejects_ambiguous_and_excluded_branches_before_fetching() {
    use git::TrackingRef::Existing;
    let (upstream, local) = remote_fixture();
    let root = local.path();
    let main = "refs/remotes/origin/main";
    let topic = "refs/remotes/origin/topic";
    run(root, &["update-ref", topic, "main"]);
    run(upstream.path(), &["branch", "-f", "main", "topic"]);
    let before = git::git(root, &["show-ref"]).unwrap();
    let op = crate::operation::Operation::default();
    for spec in [
        "+refs/heads/topic:refs/remotes/origin/main",
        "^refs/heads/topic",
    ] {
        run(root, &["config", "--add", "remote.origin.fetch", spec]);
        assert!(
            op.fetch_latest(root, [Existing(main), Existing(topic)])
                .is_err(),
            "{spec}"
        );
        assert_eq!(git::git(root, &["show-ref"]).unwrap(), before);
        run(
            root,
            &[
                "config",
                "--replace-all",
                "remote.origin.fetch",
                "+refs/heads/main:refs/remotes/origin/main",
            ],
        );
    }
}

pub(super) fn choose_branch(
    view: &gpui::Entity<crate::viewer::Viewer>,
    cx: &mut VisualTestContext,
    side: RefSide,
    name: &str,
) {
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Branch(side), w, cx);
            let id = v
                .picker
                .as_ref()
                .unwrap()
                .branches
                .iter()
                .position(|b| b.name == name)
                .unwrap();
            v.choose_result(id, w, cx);
        })
    });
    cx.run_until_parked();
}

#[gpui::test]
fn local_picks_reuse_the_remote_target_for_one_hour_from_fetch(cx: &mut gpui::TestAppContext) {
    let (upstream, local) = remote_fixture();
    let origin = upstream.path();
    let root = local.path();
    run(root, &["branch", "feature"]);
    let original = revision_id(root, "main");
    let advanced = revision_id(origin, "topic");
    let (_data, view, cx) = open_view(&local, cx);
    let choose = |cx: &mut VisualTestContext, source: &str, expected: &str| {
        choose_branch(&view, cx, RefSide::Source, source);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.error.is_empty(), "{}", v.error);
            assert_eq!(v.review.source, source);
            assert_eq!(v.review.target_tip, expected);
            assert!(v.review.pins.target.is_none());
        });
        assert_eq!(revision_id(root, "origin/main"), expected);
    };

    // A tracking ref present at startup has no verified fetch time.
    run(origin, &["branch", "-f", "main", "topic"]);
    choose(cx, "feature", &advanced);
    run(origin, &["branch", "-f", "main", &original]);
    advance_animation(cx, 3_599_999);
    choose(cx, "main", &advanced);
    advance_animation(cx, 1);
    choose(cx, "feature", &original);

    // A missing ref invalidates the snapshot even within the new hour.
    run(root, &["update-ref", "-d", "refs/remotes/origin/main"]);
    run(origin, &["branch", "-f", "main", "topic"]);
    choose(cx, "main", &advanced);

    run(origin, &["branch", "-f", "main", &original]);
    for checkout in [origin, root] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.open_checkout(checkout.into(), cx)));
        cx.run_until_parked();
    }
    choose(cx, "feature", &original);
}

#[gpui::test]
fn picking_fetches_the_selected_remote_and_refresh_fetches_both(cx: &mut gpui::TestAppContext) {
    let (upstream, local) = remote_fixture();
    let origin = upstream.path();
    let root = local.path();
    let original = revision_id(root, "main");
    run(
        root,
        &["update-ref", "refs/remotes/origin/topic", &original],
    );
    let (_data, view, cx) = open_view(&local, cx);
    let refresh = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
    };
    let check = |cx: &mut VisualTestContext, head: &str, tip: &str| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.head, head, "{}", v.error);
            assert_eq!(v.review.target_tip, tip);
            assert_eq!(v.review.base, tip);
            assert!(v.load_progress().is_none());
        });
    };
    choose_branch(&view, cx, RefSide::Target, "origin/main");
    run(origin, &["branch", "-f", "main", "topic"]);
    run(origin, &["commit", "--allow-empty", "-qm", "advanced"]);
    choose_branch(&view, cx, RefSide::Source, "origin/topic");
    let advanced = revision_id(origin, "topic");
    let tip = revision_id(origin, "main");
    check(cx, &advanced, &original);
    assert_eq!(revision_id(root, "origin/main"), original);
    run(origin, &["commit", "--allow-empty", "-qm", "newer source"]);
    choose_branch(&view, cx, RefSide::Target, "origin/main");
    check(cx, &advanced, &tip);
    assert_eq!(revision_id(root, "origin/main"), tip);
    assert_eq!(revision_id(root, "origin/topic"), advanced);
    // Rewrite both tips and keep the checkout untouched.
    run(origin, &["branch", "-f", "main", &original]);
    run(origin, &["switch", "-q", "main"]);
    run(origin, &["branch", "-f", "topic", &tip]);
    refresh(cx);
    check(cx, &tip, &original);
    assert_eq!(revision_id(root, "HEAD"), original);
    // Latest must not trust the commit that happened to be first when the picker opened.
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx);
        })
    });
    cx.run_until_parked();
    run(origin, &["switch", "-q", "topic"]);
    run(origin, &["branch", "-f", "main", &tip]);
    run(
        origin,
        &["commit", "--allow-empty", "-qm", "moved while choosing"],
    );
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let current = revision_id(origin, "topic");
    check(cx, &current, &original);
    advance_animation(cx, 200);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    // A deleted target must fail the whole comparison, even with a cached ref.
    run(origin, &["branch", "-D", "main"]);
    run(origin, &["commit", "--allow-empty", "-qm", "late source"]);
    refresh(cx);
    check(cx, &current, &original);
    assert_eq!(revision_id(root, "origin/topic"), current);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.error.contains("origin/main"), "{}", v.error);
        assert!(!v.error.contains("origin/topic"), "{}", v.error);
    });
}

#[gpui::test]
fn slow_picker_shows_one_cancellable_toast_and_ignores_late_results(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let (release, gate) = async_channel::bounded(1);
    let head = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.comparison_gate = Some(gate);
            v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
            let main = v
                .picker
                .as_ref()
                .unwrap()
                .branches
                .iter()
                .position(|b| b.name == "main")
                .unwrap();
            v.choose_result(main, w, cx);
            v.review.head.clone()
        })
    });
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.review_toasts(cx)
                    .iter()
                    .filter(|t| t.kind == crate::viewer::ToastKind::LoadProgress)
                    .count()
            })
        })
    };
    advance_animation(cx, 149);
    assert_eq!(count(cx), 0);
    advance_animation(cx, 1);
    assert_eq!(count(cx), 1);
    cx.simulate_keystrokes("escape");
    advance_animation(cx, 350);
    assert_eq!(count(cx), 1);
    let cancel = cx.debug_bounds("Cancel comparison").unwrap();
    cx.simulate_click(cancel.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(count(cx), 0);
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.head, head);
        assert!(v.pending.is_none() && v.incoming.is_none() && v.load_progress().is_none());
        assert!(v.error.is_empty());
    });
}

#[test]
fn remote_discovery_respects_tracking_refs_and_only_fetches_the_selected_head() {
    let (upstream, local) = remote_fixture();
    let root = local.path();
    run(
        root,
        &["remote", "add", "mirror", upstream.path().to_str().unwrap()],
    );
    run(
        root,
        &[
            "remote",
            "add",
            "offline",
            root.join("missing").to_str().unwrap(),
        ],
    );
    let refs = git::compare(root, "main", "main").unwrap().refs;
    let known = refs.len();
    let discovery = git::discover_branches(root, &[]).unwrap();
    assert_eq!(discovery.failed, ["offline"]);
    let merged = git::merge_branches(&refs, &discovery.heads);
    let added = &merged[known..];
    assert_eq!(
        added.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        [
            "mirror/main",
            "mirror/team/other",
            "mirror/team/published",
            "mirror/topic",
            "origin/team/other",
            "origin/team/published",
            "origin/topic"
        ]
    );
    let list = || {
        String::from_utf8(
            git::git(
                root,
                &["for-each-ref", "--format=%(refname)", "refs/remotes"],
            )
            .unwrap(),
        )
        .unwrap()
    };
    let before = list();
    assert!(!before.contains("team/"));
    let branch = added
        .iter()
        .find(|r| r.name == "origin/team/published")
        .unwrap();
    let op = crate::operation::Operation::default();
    op.fetch_latest(
        root,
        [git::TrackingRef::Discovered(branch.fetch.as_ref().unwrap())],
    )
    .unwrap();
    assert_eq!(
        branch
            .fetch
            .as_ref()
            .unwrap()
            .short_name(&op, root)
            .unwrap(),
        branch.name
    );
    assert_eq!(
        list(),
        format!("{before}refs/remotes/origin/team/published\n")
    );
    assert_eq!(
        git::git(root, &["symbolic-ref", "--short", "HEAD"]).unwrap(),
        b"main\n"
    );
    assert_eq!(
        git::git(root, &["config", "remote.origin.fetch"]).unwrap(),
        b"+refs/heads/main:refs/remotes/origin/main\n"
    );
    assert!(
        git::git(root, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    );
}

fn open_gated_picker(
    cx: &mut VisualTestContext,
    view: &gpui::Entity<crate::viewer::Viewer>,
    side: RefSide,
) -> async_channel::Sender<()> {
    let (release, gate) = async_channel::bounded(1);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.discovery_gate = Some(gate);
            v.pick_revision(PickerKind::Branch(side), w, cx);
        })
    });
    cx.run_until_parked();
    release
}

fn assert_cached_picker(cx: &mut VisualTestContext, view: &gpui::Entity<crate::viewer::Viewer>) {
    // GPUI retains debug bounds from earlier frames, so check the render condition directly.
    cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        assert!(!picker.show_discovery_spinner());
        assert!(
            picker
                .branches
                .iter()
                .any(|b| b.name == "origin/team/published")
        );
    });
}

#[gpui::test]
fn remote_cache_expires_after_completion_and_preserves_the_highlight(
    cx: &mut gpui::TestAppContext,
) {
    let (upstream, local) = remote_fixture();
    let (_data, view, cx) = open_view(&local, cx);
    let first = open_gated_picker(cx, &view, RefSide::Source);
    cx.simulate_keystrokes("escape");
    advance_animation(cx, 60_000);
    first.try_send(()).unwrap();
    cx.run_until_parked();
    advance_animation(cx, 299_999);
    let _unused = open_gated_picker(cx, &view, RefSide::Target);
    assert_cached_picker(cx, &view);
    cx.simulate_input("team/");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.discovery_gate.is_some());
        let p = v.picker.as_ref().unwrap();
        assert_eq!(p.results.len(), 2);
    });
    cx.simulate_keystrokes("escape");
    run(upstream.path(), &["branch", "-D", "team/other"]);
    run(upstream.path(), &["branch", "team/zulu", "topic"]);
    advance_animation(cx, 1);
    let refresh = open_gated_picker(cx, &view, RefSide::Source);
    assert_cached_picker(cx, &view);
    cx.simulate_input("team/");
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let selected = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let p = view.read(cx).picker.as_ref().unwrap();
            p.branches[p.results[p.selected]].name.clone()
        })
    };
    assert_eq!(selected(cx), "origin/team/published");
    refresh.try_send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(selected(cx), "origin/team/published");
    cx.update(|_, cx| {
        let p = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(
            p.results
                .iter()
                .map(|&i| p.branches[i].name.as_str())
                .collect::<Vec<_>>(),
            ["origin/team/published", "origin/team/zulu"]
        );
    });
}

#[gpui::test]
fn remote_cache_manual_refresh_retains_offline_heads_until_retry(cx: &mut gpui::TestAppContext) {
    let (upstream, local) = remote_fixture();
    let root = local.path();
    let url = upstream.path().to_str().unwrap();
    run(root, &["remote", "add", "mirror", url]);
    let (_data, view, cx) = open_view(&local, cx);
    let open = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx)
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let p = view.read(cx).picker.as_ref().unwrap();
            (
                p.branch_warning.clone(),
                p.branches
                    .iter()
                    .filter(|b| b.name.ends_with("/team/other"))
                    .map(|b| b.name.clone())
                    .collect::<Vec<_>>(),
            )
        })
    };
    assert_eq!(open(cx).1.len(), 2);
    cx.simulate_keystrokes("escape");
    run(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            root.join("missing").to_str().unwrap(),
        ],
    );
    run(upstream.path(), &["branch", "-D", "team/other"]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    let offline = open(cx);
    assert_eq!(offline.0.as_deref(), Some("Could not check origin"));
    assert_eq!(offline.1, ["origin/team/other"]);
    cx.simulate_keystrokes("escape");
    run(root, &["remote", "set-url", "origin", url]);
    advance_animation(cx, 29_999);
    assert_eq!(open(cx), offline);
    cx.simulate_keystrokes("escape");
    advance_animation(cx, 1);
    assert_eq!(open(cx), (None, vec![]));
}

#[gpui::test]
fn remote_cache_discards_pending_work_on_repository_switch(cx: &mut gpui::TestAppContext) {
    let (_upstream, local) = remote_fixture();
    let other = panels::comparison(1);
    let (_data, view, cx) = open_view(&local, cx);
    let old = open_gated_picker(cx, &view, RefSide::Source);
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_checkout(other.path().into(), cx)));
    cx.run_until_parked();
    let current = open_gated_picker(cx, &view, RefSide::Source);
    old.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("Branch discovery spinner").is_some());
    current.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        let p = v.picker.as_ref().unwrap();
        assert!(p.discovering.is_none());
        assert_eq!(p.branches.len(), v.review.refs.len());
        assert!(!p.branches.iter().any(|b| b.name.contains("team/")));
    });
}

#[gpui::test]
fn remote_branch_results_follow_the_open_picker_and_preserve_review_on_failure(
    cx: &mut gpui::TestAppContext,
) {
    let (upstream, local) = remote_fixture();
    for i in 0..12 {
        run(local.path(), &["branch", &format!("local-{i:02}")]);
    }
    let (_data, view, cx) = open_view(&local, cx);
    let first = open_gated_picker(cx, &view, RefSide::Target);
    assert!(cx.debug_bounds("Branch discovery spinner").is_some());
    cx.simulate_keystrokes("escape");
    let unused = open_gated_picker(cx, &view, RefSide::Source);
    advance_animation(cx, 150);
    cx.update(|_, cx| {
        let v = view.read(cx);
        let p = v.picker.as_ref().unwrap();
        assert!(p.discovering.is_some());
        assert_eq!(p.results.len(), v.review.refs.len());
    });
    cx.simulate_input("l");
    cx.run_until_parked();
    for _ in 0..10 {
        cx.simulate_keystrokes("down");
    }
    cx.run_until_parked();
    let page = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let p = view.read(cx).picker.as_ref().unwrap();
            (p.results[p.selected], p.scroll.offset())
        })
    };
    let before = page(cx);
    first.try_send(()).unwrap();
    cx.run_until_parked();
    assert_eq!(page(cx), before);
    assert!(cx.update(|_, cx| view.read(cx).discovery_gate.is_some()));
    drop(unused);
    cx.simulate_keystrokes("escape");
    run(upstream.path(), &["branch", "team/new", "topic"]);
    advance_animation(cx, 300_000);
    let release = open_gated_picker(cx, &view, RefSide::Source);
    assert_cached_picker(cx, &view);
    cx.simulate_input("team/new");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.is_empty()));
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.review.pins.target = Some(v.review.head.clone());
        })
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
    release.try_send(()).unwrap();
    cx.run_until_parked();
    let previous = cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.source, "origin/team/new", "{}", v.error);
        assert_eq!(v.review.pins.target.as_ref(), Some(&v.review.base));
        assert_eq!(v.review.files.len(), 1);
        (v.review.head.clone(), v.review.target.clone())
    });
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        assert_eq!(picker.commits[0].sha, previous.0);
    });
    cx.simulate_keystrokes("escape");
    let _unused = open_gated_picker(cx, &view, RefSide::Target);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.discovery_gate.is_some());
        let picker = v.picker.as_ref().unwrap();
        let mut new = picker
            .branches
            .iter()
            .filter(|b| b.name == "origin/team/new");
        assert!(new.next().unwrap().fetch.is_none());
        assert!(new.next().is_none());
    });
    run(upstream.path(), &["branch", "-D", "team/other"]);
    cx.simulate_input("team/other");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.error.contains("Could not fetch"), "{}", v.error);
        assert_eq!(v.review.head, previous.0);
        assert_eq!(v.review.target, previous.1);
        assert!(v.review.pins.target.is_some());
    });
}

#[gpui::test]
fn whole_lines_and_revisions_follow_the_clicked_side(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let common = (1..40).map(|i| format!("shared {i}\n")).collect::<String>();
    let long = format!("  λ🙂{}\n", "word ".repeat(42));
    let old = format!("removed\n\nsecond\n{common}before");
    let new = format!("{long}\nsecond\n{common}after\n");
    fs::write(root.join("code.txt"), &old).unwrap();
    commit(root, "before");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("code.txt"), &new).unwrap();
    commit(root, "after");
    let (_data, view, cx) = open_view(&repo, cx);
    let position = |cx: &mut VisualTestContext, side: Side, number: usize| {
        let id = cx.update(|_, cx| {
            view.read(cx)
                .code_file(0)
                .unwrap()
                .lines
                .iter()
                .position(|l| side.number(l) == Some(number))
                .unwrap()
        });
        let key = Box::leak(format!("code-0-{id}-{}", side.label()).into_boxed_str());
        let bounds = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        point(bounds.left() + px(3.), bounds.center().y)
    };
    let copy = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("cmd-c");
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
    };
    for (split, files) in [(true, false), (false, false), (false, true)] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if !v.state.show_whitespace {
                    v.toggle_whitespace(cx);
                }
                v.switch_layout(split, cx);
                if files {
                    v.switch_view(true, w, cx);
                    v.open_snapshot_file(Path::new("code.txt"), OpenMode::Preview, cx);
                } else {
                    assert!(
                        v.rows
                            .iter()
                            .any(|r| matches!(r, crate::viewer::Row::Gap(..)))
                    );
                }
            })
        });
        advance_animation(cx, WORKSPACE_MS);
        let first = position(cx, Side::Source, 1);
        let blank = position(cx, Side::Source, 2);
        let third = position(cx, Side::Source, 3);
        click_count(cx, first, 3);
        assert_eq!(copy(cx), long);
        if !files {
            cx.update(|_, cx| {
                let v = view.read(cx);
                let (a, b) = v.selection.unwrap();
                let note = Note::from_range(&v.review, a, b).unwrap();
                assert_eq!(
                    (note.first, note.last, note.end_col),
                    (1, 1, long.len() - 1)
                );
                assert_eq!(note.excerpt, long.trim_end_matches('\n'));
            });
        }
        click_count(cx, blank, 3);
        assert_eq!(copy(cx), "\n");
        if !files {
            cx.update(|_, cx| {
                let v = view.read(cx);
                let (a, b) = v.selection.unwrap();
                let note = Note::from_range(&v.review, a, b).unwrap();
                assert_eq!((note.first, note.last, note.end_col), (2, 2, 0));
            });
        }
        for (start, end) in [(first, third), (third, first)] {
            cx.simulate_event(MouseDownEvent {
                position: start,
                button: MouseButton::Left,
                click_count: 3,
                ..Default::default()
            });
            cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            cx.run_until_parked();
            assert_eq!(copy(cx), format!("{long}\nsecond\n"));
        }
        if !files {
            let base = position(cx, Side::Base, 1);
            click_count(cx, base, 4);
            assert_eq!(copy(cx), old);
            cx.simulate_keystrokes("cmd-a");
            assert_eq!(copy(cx), cx.update(|_, cx| view.read(cx).diff_text(0)));
            click_count(cx, third, 5);
            assert_eq!(copy(cx), new);
        }
        click_count(cx, first, 4);
        assert_eq!(copy(cx), new);
        if split {
            // Searching the entire selection reveals the fold. Exercise both layouts first.
            cx.simulate_keystrokes("escape");
            continue;
        }
        cx.simulate_keystrokes("cmd-f");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.ui.find.read(cx).value().as_str(), new);
            assert_eq!(v.hits.len(), 1);
        });
        cx.simulate_keystrokes("escape escape");
        cx.run_until_parked();
    }
}

#[gpui::test]
fn note_action_uses_the_panel_entrance(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let pos = cx.debug_bounds("code-0-2-source").unwrap().center();
    let bounds = |cx: &mut VisualTestContext| cx.debug_bounds("Add note").unwrap();
    click_count(cx, pos, 3);
    let start = bounds(cx);
    advance_animation(cx, 75);
    let mid = bounds(cx);
    advance_animation(cx, 75);
    let end = bounds(cx);
    assert!(start.size.width < mid.size.width && mid.size.width <= end.size.width);
    assert!((start.size.width - end.size.width * 0.97).abs() <= px(1.5));
    advance_animation(cx, 180);
    assert_eq!(bounds(cx), end);
    assert!(cx.debug_bounds("Diff pane").unwrap().contains(&end.origin));
    click_count(cx, pos, 1);
    click_count(cx, pos, 3);
    assert_eq!(bounds(cx), start);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_animation(crate::store::Animation::Floating, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(bounds(cx), end);
    click_count(cx, end.center(), 1);
    assert!(cx.update(|_, cx| view.read(cx).draft.is_some()));
}

#[gpui::test]
fn trailing_hidden_lines_match_the_side_inset_until_fully_revealed(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let path = root.join("context.txt");
    let tail = "unchanged\n".repeat(41);
    fs::write(&path, format!("before\n{tail}")).unwrap();
    commit(root, "before");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(&path, format!("after\n{tail}")).unwrap();
    commit(root, "after");

    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(1400.)));
    cx.run_until_parked();
    let card = |cx: &mut VisualTestContext| {
        let pane = cx.debug_bounds("Diff pane").unwrap();
        cx.update(|_, cx| view.read(cx).visible_cards(pane)[0].bounds)
    };
    for (split, action) in [
        (true, "Reveal 20 lines below"),
        (false, "Reveal 18 lines below"),
    ] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        advance_animation(cx, WORKSPACE_MS);
        let reveal = cx.debug_bounds(action).unwrap();
        let bounds = card(cx);
        assert_eq!(reveal.left() - bounds.left(), px(12.));
        assert_eq!(bounds.bottom() - reveal.bottom(), px(12.));
        click_count(cx, reveal.center(), 1);
    }
    let end = cx.update(|_, cx| {
        let v = view.read(cx);
        v.scroll.bounds_for_item(v.rows.len() - 1).unwrap()
    });
    assert_eq!(end.size.height, px(crate::cards::CARD_BOTTOM));
}

#[gpui::test]
fn small_folds_disappear_on_click_find_and_note_navigation(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Row;
    let repo = repository();
    let root = repo.path();
    let mut lines = (1..=51).map(|n| format!("line{n:02}")).collect::<Vec<_>>();
    fs::write(root.join("context.txt"), lines.join("\n")).unwrap();
    commit(root, "before");
    run(root, &["switch", "-qc", "feature"]);
    lines[8].push(' ');
    lines[9] = "first change".into();
    lines[41] = "second change".into();
    fs::write(root.join("context.txt"), lines.join("\n")).unwrap();
    commit(root, "after");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.switch_layout(true, cx);
            if !v.state.show_whitespace {
                v.toggle_whitespace(cx);
            }
            // The edit on line 9 leaves just five leading lines outside context.
            let file = v.code_file(0).unwrap();
            assert_eq!(
                file.gaps.iter().map(|g| g.hidden.len()).collect::<Vec<_>>(),
                [0, 25, 6]
            );
            assert!(!v.rows.contains(&Row::Gap(0, 0)));
            let first = file.lines.iter().position(|l| l.new == Some(1)).unwrap();
            assert!(v.rows.contains(&Row::Code(0, Some(first), Some(first))));
            v.switch_layout(false, cx);
            v.toggle_whitespace(cx);
            // Ignoring the whitespace edit moves the first real change to line 10.
            let diff = v.projection(0).unwrap();
            assert_eq!(
                diff.gaps.iter().map(|g| g.hidden.len()).collect::<Vec<_>>(),
                [6, 25, 6]
            );
        })
    });
    cx.run_until_parked();
    let reveal = cx.debug_bounds("Reveal 25 lines below").unwrap();
    assert!(cx.debug_bounds("Reveal 25 lines above").is_none());
    cx.simulate_click(reveal.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.rows.contains(&Row::Gap(0, 1)));
            assert!(v.rows.contains(&Row::Gap(0, 0)));
            v.search("line06", true, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.hits.len(), 1);
            assert!(!v.rows.contains(&Row::Gap(0, 0)));
            assert!(v.rows.contains(&Row::Gap(0, 2)));
            let line = v
                .code_file(0)
                .unwrap()
                .lines
                .iter()
                .position(|l| l.new == Some(46))
                .unwrap();
            let start = Pos {
                file: 0,
                side: Side::Source,
                line,
                byte: 0,
            };
            let note = Note::from_range(&v.review, start, Pos { byte: 3, ..start }).unwrap();
            v.state.notes.push(note);
            v.anchors();
            v.go_to_note(0, w, cx);
            assert!(v.rows.contains(&Row::Note(0, 0)));
            assert!(!v.rows.iter().any(|row| matches!(row, Row::Gap(..))));
        })
    });
}

#[gpui::test]
fn code_drag_scrolls_in_both_directions_and_stays_in_its_file(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let common = "hidden λ\n".repeat(24);
    fs::write(root.join("code.txt"), format!("old\n{common}removed\n")).unwrap();
    commit(root, "before");
    run(root, &["switch", "-qc", "feature"]);
    let long = "中文 wrapped 🙂 ".repeat(15);
    let body = (0..74).map(|i| format!("new {i} λ\n")).collect::<String>();
    let source = format!("{long}\n{common}{body}");
    fs::write(root.join("code.txt"), &source).unwrap();
    fs::write(root.join("next.txt"), "unrelated\n".repeat(60)).unwrap();
    commit(root, "after");
    let (_data, view, cx) = open_view(&repo, cx);
    let top = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let p = view.read(cx).document_scroll().logical_scroll_top();
            (p.item_ix, p.offset_in_item)
        })
    };
    let drag = |cx: &mut VisualTestContext, at, count| {
        for _ in 0..count {
            cx.simulate_mouse_move(at, MouseButton::Left, Default::default());
            cx.run_until_parked();
        }
    };
    for (split, files) in [(true, false), (false, false), (false, true)] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(1, w, cx);
                v.switch_layout(split, cx);
                if files {
                    v.switch_view(true, w, cx);
                    v.open_snapshot_file(Path::new("code.txt"), OpenMode::Preview, cx);
                } else {
                    v.scroll.scroll_to(gpui::ListOffset::default());
                    assert!(
                        v.rows
                            .iter()
                            .any(|r| matches!(r, crate::viewer::Row::Gap(..)))
                    );
                }
            })
        });
        advance_animation(cx, WORKSPACE_MS);
        let (viewport, line) = cx.update(|_, cx| {
            let v = view.read(cx);
            (
                v.document_scroll().viewport_bounds(),
                v.code_file(0)
                    .unwrap()
                    .lines
                    .iter()
                    .position(|l| l.new == Some(1))
                    .unwrap(),
            )
        });
        let key = Box::leak(format!("code-0-{line}-source").into_boxed_str());
        let first = cx.debug_bounds(key).unwrap();
        assert!(first.size.height > px(18.));
        let down = point(viewport.left() - px(30.), viewport.bottom() + px(160.));
        let up = point(viewport.right(), viewport.top() - px(160.));
        cx.simulate_event(MouseDownEvent {
            position: first.center(),
            button: MouseButton::Left,
            click_count: 3,
            ..Default::default()
        });
        drag(cx, down, 5);
        let middle = top(cx);
        assert!(middle.0 > 2, "{middle:?} split={split}, files={files}");
        drag(cx, viewport.center(), 2);
        assert_eq!(top(cx), middle);
        drag(cx, up, 3);
        assert!(top(cx).0 < middle.0);
        drag(cx, down, 35);
        let bottom = top(cx);
        drag(cx, down, 2);
        assert_eq!(top(cx), bottom);
        cx.simulate_mouse_up(down, MouseButton::Left, Default::default());
        cx.run_until_parked();
        drag(cx, up, 2);
        assert_eq!(top(cx), bottom);
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(copied, source, "split={split}, files={files}");
        cx.update(|_, cx| {
            let v = view.read(cx);
            let (a, b) = v.selection.unwrap();
            assert_eq!((a.file, b.file), (0, 0));
            assert_eq!((a.side, b.side), (Side::Source, Side::Source));
            assert!(v.selection_drag.is_none());
        });
    }
}

#[gpui::test]
fn input_drag_scrolls_only_the_focused_find_or_note_field(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, cx);
    let text = (0..45)
        .map(|i| format!("line{i} 中文\n"))
        .collect::<String>();
    for find in [true, false] {
        let field = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if find {
                    v.show_find(Some(text.clone()), w, cx);
                    v.ui.find.clone()
                } else {
                    v.close_find(w, cx);
                    let line = v
                        .code_file(0)
                        .unwrap()
                        .lines
                        .iter()
                        .position(|l| l.new == Some(1))
                        .unwrap();
                    let start = Pos {
                        file: 0,
                        side: Side::Source,
                        line,
                        byte: 0,
                    };
                    v.begin_range_note((start, Pos { byte: 3, ..start }), w, cx);
                    v.ui.note
                        .update(cx, |s, cx| s.set_value(text.clone(), w, cx));
                    v.ui.note.clone()
                }
            })
        });
        advance_animation(cx, WORKSPACE_MS);
        cx.simulate_keystrokes("cmd-up");
        cx.run_until_parked();
        let viewport = cx
            .debug_bounds(if find {
                "Find text input"
            } else {
                "Note text input"
            })
            .unwrap();
        let content = |cx: &mut VisualTestContext| {
            cx.debug_bounds(if find {
                "Find text input content"
            } else {
                "Note text input content"
            })
            .unwrap()
        };
        let initial = content(cx);
        assert!(
            initial.size.height > viewport.size.height * 2.,
            "find={find} {initial:?} {viewport:?}"
        );
        let parent = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let top = view.read(cx).scroll.logical_scroll_top();
                (top.item_ix, top.offset_in_item)
            })
        };
        let before = parent(cx);
        let start = point(viewport.left() + px(10.), viewport.top() + px(12.));
        let end = point(viewport.center().x, viewport.bottom() + px(90.));
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        let drag = |cx: &mut VisualTestContext, at, times| {
            for _ in 0..times {
                cx.simulate_mouse_move(at, MouseButton::Left, Default::default());
                cx.run_until_parked();
            }
        };
        drag(cx, end, 6);
        let lower = content(cx).top();
        assert!(
            initial.top() - lower > viewport.size.height,
            "find={find} {initial:?} {lower:?} {viewport:?}"
        );
        drag(cx, viewport.center(), 2);
        assert_eq!(content(cx).top(), lower);
        drag(cx, point(end.x, viewport.top() - px(100.)), 2);
        assert!(content(cx).top() > lower);
        drag(cx, end, 4);
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        cx.run_until_parked();
        let released = content(cx).top();
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert!(copied.contains("line12 中文"), "find={find}, {copied}");
        assert_eq!(parent(cx), before, "find={find}");
        assert_eq!(content(cx).top(), released);
        cx.simulate_input("replace");
        cx.simulate_keystrokes("cmd-z");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| field.read(cx).value().to_string()), text);
    }
}

#[gpui::test]
fn code_drag_stops_when_focus_moves_to_find(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    advance_animation(cx, WORKSPACE_MS);
    let line = cx.update(|_, cx| {
        view.read(cx)
            .code_file(0)
            .unwrap()
            .lines
            .iter()
            .position(|l| l.new == Some(1))
            .unwrap()
    });
    let key = Box::leak(format!("code-0-{line}-source").into_boxed_str());
    let first = cx
        .debug_bounds(key)
        .unwrap_or_else(|| panic!("missing {key}"));
    let viewport = cx.update(|_, cx| view.read(cx).scroll.viewport_bounds());
    let start = point(first.left() + px(3.), first.center().y);
    let near_edge = point(start.x, viewport.bottom() - px(3.));
    let top = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let top = view.read(cx).scroll.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        })
    };
    let before = top(cx);
    click_count(cx, start, 1);
    cx.simulate_mouse_move(near_edge, None, Default::default());
    cx.run_until_parked();
    assert_eq!(top(cx), before);
    cx.simulate_event(MouseDownEvent {
        position: start,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    for _ in 0..4 {
        cx.simulate_mouse_move(near_edge, MouseButton::Left, Default::default());
        cx.run_until_parked();
    }
    assert!(top(cx) > before);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let text = v.selected_code().unwrap();
            assert!(text.starts_with("first\nsecond\n"));
            assert!(text.ends_with("first") || text.ends_with("second"));
            v.show_find(None, w, cx);
        })
    });
    cx.run_until_parked();
    let stopped = top(cx);
    cx.simulate_mouse_move(near_edge, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert_eq!(top(cx), stopped);
    assert!(cx.update(|_, cx| view.read(cx).selection_drag.is_none()));
    cx.simulate_mouse_up(near_edge, MouseButton::Left, Default::default());
}
