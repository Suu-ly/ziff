use super::*;
use gpui::{ListOffset, Modifiers, MouseButton, Pixels, Point, VisualTestContext, point, px};

fn secondary_click(cx: &mut VisualTestContext, position: Point<Pixels>, button: MouseButton) {
    let modifiers = Modifiers {
        control: button == MouseButton::Left,
        ..Default::default()
    };
    cx.simulate_mouse_down(position, button, modifiers);
    cx.simulate_mouse_up(position, button, modifiers);
    cx.run_until_parked();
}

fn menu(cx: &mut VisualTestContext, selector: &'static str, button: MouseButton) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing {selector}"));
    secondary_click(cx, bounds.center(), button);
}

fn change_view(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
}

fn copy_path(cx: &mut VisualTestContext) -> String {
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
}

#[gpui::test]
fn sticky_header_folds_a_root_file_without_copying(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()));
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(ListOffset {
                item_ix: 5,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let header = cx.debug_bounds("sticky-0").unwrap();
    let check = cx.debug_bounds("review-file-0").unwrap();
    let blank = point(check.left() - px(2.), header.center().y);
    assert!(cx.debug_bounds("directory-path-0").is_none());
    cx.simulate_click(blank, Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
        let v = view.read(cx);
        assert!(v.collapsed.contains(&0) && v.reviewed.is_empty());
    });
    let name = cx.debug_bounds("file-name-0").unwrap();
    cx.simulate_click(name.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).collapsed.is_empty()));
    assert!(cx.debug_bounds("Success text").is_none());
    menu(cx, "file-name-0", MouseButton::Right);
    assert_eq!(copy_path(cx), "file00.txt");
}

fn file_status_comparison() -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/deleted.txt"), "removed").unwrap();
    fs::write(root.join("src/modified.txt"), "before").unwrap();
    fs::write(root.join("src/old.txt"), "unchanged").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("src/added.txt"), "new").unwrap();
    fs::remove_file(root.join("src/deleted.txt")).unwrap();
    fs::write(root.join("src/modified.txt"), "after").unwrap();
    run(root, &["mv", "src/old.txt", "src/renamed.txt"]);
    commit(root, "change files");
    repo
}

fn hover_target(cx: &mut VisualTestContext, target: &'static str) {
    let at = cx.debug_bounds(target).expect(target).center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.run_until_parked();
}

fn tooltip_bounds(cx: &mut VisualTestContext) -> gpui::Bounds<Pixels> {
    cx.debug_bounds("Hover tooltip").expect("visible tooltip")
}

fn check_tooltip_switch(cx: &mut VisualTestContext, targets: (&'static str, &'static str)) {
    let (parent, child) = targets;
    hover_target(cx, parent);
    advance_animation(cx, 500);
    advance_animation(cx, 150);
    let original = tooltip_bounds(cx);
    hover_target(cx, child);
    let switched = tooltip_bounds(cx);
    assert_ne!(switched, original, "switch to {child}");
    advance_animation(cx, 150);
    assert_eq!(
        tooltip_bounds(cx),
        switched,
        "{child} should open at full size"
    );
    hover_target(cx, parent);
    assert_eq!(tooltip_bounds(cx), original, "return to {parent}");
    advance_animation(cx, 150);
    assert_eq!(tooltip_bounds(cx), original);
}

#[gpui::test]
fn tooltip_switches_instantly_between_nested_targets(cx: &mut gpui::TestAppContext) {
    let repo = file_status_comparison();
    let (_data, view, cx) = open_view(&repo, cx);
    check_tooltip_switch(cx, ("sidebar-name-3", "sidebar-status-3"));
    check_tooltip_switch(cx, ("file-name-3", "file-status-3"));
    change_view(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("src/renamed.txt"), OpenMode::Permanent, cx);
        })
    });
    advance_animation(cx, 0);
    check_tooltip_switch(cx, ("tab-label-src/renamed.txt", "close-src/renamed.txt"));
    let close = cx.debug_bounds("close-src/renamed.txt").unwrap();
    cx.simulate_click(close.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
}

#[gpui::test]
fn tooltip_keeps_the_delay_and_respects_floating_motion(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    hover_target(cx, "Open Find");
    advance_animation(cx, 499);
    assert!(cx.debug_bounds("Hover tooltip").is_none());
    hover_target(cx, "review-file-0");
    advance_animation(cx, 100);
    assert!(cx.debug_bounds("Hover tooltip").is_none());
    advance_animation(cx, 400);
    let start = tooltip_bounds(cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle_animation(Animation::Floating, cx)));
    cx.run_until_parked();
    let end = tooltip_bounds(cx);
    assert!(end.size.width > start.size.width);
    cx.simulate_event(gpui::MouseExitEvent::default());
    hover_target(cx, "Open Find");
    advance_animation(cx, 499);
    assert!(cx.debug_bounds("Tip Find (⌘F)").is_none());
    advance_animation(cx, 1);
    assert!(cx.debug_bounds("Tip Find (⌘F)").is_some());
    let disabled = tooltip_bounds(cx);
    assert_ne!(disabled.origin, end.origin);
    advance_animation(cx, 150);
    assert_eq!(tooltip_bounds(cx), disabled);
}

#[gpui::test]
fn tree_and_header_tooltips_follow_the_file_or_status_icon(cx: &mut gpui::TestAppContext) {
    let repo = file_status_comparison();

    // GPUI retains debug bounds. Use a fresh window for each view and check
    // each tooltip the first time it appears, including moves within a row.
    for in_tree in [true, false] {
        let (_data, view, cx) = open_view(&repo, cx);
        let mut hover = |tree, header, expected| {
            let target = if in_tree { tree } else { header };
            assert!(cx.debug_bounds(expected).is_none(), "early {expected}");
            hover_target(cx, target);
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(550));
            cx.run_until_parked();
            assert!(cx.debug_bounds(expected).is_some(), "{target}: {expected}");
        };
        hover("sidebar-status-0", "file-status-0", "Tip File added");
        hover("sidebar-name-0", "file-name-0", "Tip src/added.txt");
        hover("sidebar-name-1", "file-name-1", "Tip src/deleted.txt");
        hover("sidebar-status-1", "file-status-1", "Tip File deleted");
        hover("sidebar-name-2", "file-name-2", "Tip src/modified.txt");
        hover("sidebar-status-3", "file-status-3", "Tip Renamed or moved");
        hover("sidebar-name-3", "old-path-3", "Tip src/renamed.txt");

        if in_tree {
            let badge = cx.debug_bounds("sidebar-status-3").unwrap();
            cx.simulate_click(badge.center(), Modifiers::default());
            cx.run_until_parked();
            assert_eq!(cx.update(|_, cx| view.read(cx).active_file), Some(3));
        }
    }
}

#[gpui::test]
fn renamed_paths_fit_the_header_at_every_zoom(cx: &mut gpui::TestAppContext) {
    use crate::fonts::InterfaceFont;

    let repo = repository();
    let root = repo.path();
    let folder = "long-directory-".repeat(8);
    fs::create_dir(root.join(&folder)).unwrap();
    let old = format!("{folder}/before.txt");
    let new = format!("{folder}/after.txt");
    fs::write(root.join(&old), "unchanged").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    run(root, &["mv", &old, &new]);
    commit(root, "rename");
    let (_data, view, cx) = open_view(&repo, cx);
    for (width, font) in [
        (850., InterfaceFont::GoogleSans),
        (1600., InterfaceFont::Inter),
    ] {
        cx.simulate_resize(gpui::size(px(width), px(900.)));
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.select_interface_font(font, cx);
                v.change_zoom(0, w, cx);
                v.change_zoom(-1, w, cx);
            })
        });
        for step in [-1, 1, 1, 1, 1, 1, 1, 1, 1] {
            let zoom = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.change_zoom(step, w, cx);
                    v.state.zoom
                })
            });
            cx.run_until_parked();
            let header = cx.debug_bounds("card-title-0").unwrap();
            let old = cx.debug_bounds("old-path-0").unwrap();
            let new = cx.debug_bounds("new-path-0").unwrap();
            for path in [old, new] {
                assert!((path.size.height - zoom.px(16.)).abs() <= px(1.));
                assert!(path.top() >= header.top() && path.bottom() <= header.bottom());
            }
            if width == 850. {
                assert!(new.top() >= old.bottom() - px(1.), "{old:?} {new:?}");
            }
        }
    }
}

#[gpui::test]
fn diff_header_folds_on_either_rename_path_without_copying(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/old.txt"), "unchanged").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    run(root, &["mv", "src/old.txt", "src/new.txt"]);
    commit(root, "rename");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into())));
    for id in [
        "file-name-0",
        "old-path-0",
        "new-path-0",
        "file-status-0",
        "rename-arrow-0",
    ] {
        let collapsed = cx.update(|_, cx| view.read(cx).collapsed.contains(&0));
        let bounds = cx.debug_bounds(id).unwrap();
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_ne!(view.read(cx).collapsed.contains(&0), collapsed, "{id}");
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
        });
    }
    assert!(cx.debug_bounds("Success text").is_none());
}

#[gpui::test]
fn diff_header_folds_on_directory_labels_and_keeps_context_menu_copy(
    cx: &mut gpui::TestAppContext,
) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("base"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    let directory = "nested-directory-".repeat(5);
    let path = format!("{directory}/test.txt");
    fs::create_dir(root.join(directory)).unwrap();
    fs::write(root.join(&path), "new").unwrap();
    commit(root, "nested");
    let (_data, view, cx) = open_view(&repo, cx);
    let label = cx.debug_bounds("directory-path-0").unwrap();
    let blank = point(label.right() + px(2.), label.center().y);
    assert!(blank.x < cx.debug_bounds("review-file-0").unwrap().left());
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into())));
    for position in [blank, label.center()] {
        cx.simulate_click(position, Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).collapsed.contains(&0), position == blank);
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
        });
    }
    cx.simulate_resize(gpui::size(px(650.), px(550.)));
    cx.run_until_parked();
    let short = cx.debug_bounds("directory-path-0").unwrap();
    assert!(short.size.width < label.size.width && short.size.width > px(0.));
    cx.simulate_click(short.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(view.read(cx).collapsed.contains(&0));
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
    });
    assert!(cx.debug_bounds("Success text").is_none());
    menu(cx, "directory-path-0", MouseButton::Right);
    assert_eq!(copy_path(cx), path);
    assert!(cx.debug_bounds("Success text").is_some());
}

#[gpui::test]
fn folders_and_file_header_copy_repository_paths(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("base"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::create_dir_all(root.join("src/nested")).unwrap();
    fs::write(root.join("src/a.txt"), "a").unwrap();
    let path = format!("src/nested/{}.txt", "very-long-name".repeat(10));
    fs::write(root.join(&path), "b").unwrap();
    commit(root, "nested files");
    let (_data, view, cx) = open_view(&repo, cx);
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
    };

    menu(cx, "folder-src/nested", MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in Editor").is_none());
    assert!(cx.debug_bounds("Context Add to group").is_some());
    let copy = cx.debug_bounds("Context Copy File Path").unwrap();
    cx.simulate_click(copy.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(clipboard(cx), "src/nested");
    assert!(cx.debug_bounds("Success text").is_some());

    change_view(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new(&path), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    menu(cx, "folder-src", MouseButton::Left);
    assert!(cx.debug_bounds("Context Open in Editor").is_none());
    // With only Copy File Path available, Down wraps to the same action.
    assert_eq!(copy_path(cx), "src");
    let folder = cx.update(|_, cx| view.read(cx).toasts.ids());
    assert_eq!(folder.len(), 1);

    let header = cx.debug_bounds("File header").unwrap();
    cx.simulate_click(header.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(clipboard(cx), path);
    assert!(cx.debug_bounds("Success text").is_some());
    let original = cx.update(|_, cx| view.read(cx).toasts.ids());
    assert_eq!(original.len(), 1);
    assert_ne!(original, folder);
    advance_animation(cx, 300);
    menu(cx, "File header", MouseButton::Right);
    assert_eq!(copy_path(cx), path);
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(original[0], 1.)]);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("src/a.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_click(header.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(clipboard(cx), "src/a.txt");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let toasts = v.review_toasts(cx);
            assert_eq!(toasts.len(), 1);
            assert_ne!(toasts[0].id, original[0]);
            assert_eq!(toasts[0].message, "File path copied");
            assert!(toasts[0].flash.is_none());
        })
    });
}

#[gpui::test]
fn dragging_off_the_editor_button_does_not_copy_the_file_path(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    change_view(cx);
    let file = cx.debug_bounds("tracked-0").unwrap().center();
    cx.simulate_click(file, Modifiers::default());
    cx.run_until_parked();

    let editor = cx.debug_bounds("Open source file").unwrap().center();
    let header = cx.debug_bounds("File header").unwrap().center();
    let request = cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into()));
        view.read(cx).editor_request
    });
    cx.simulate_mouse_down(editor, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(header, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(header, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).editor_request, request);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
    });

    cx.simulate_click(header, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "file00.txt"
    );
}

#[gpui::test]
fn submodule_header_allows_copying_but_has_no_editor_action(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    let oid = revision_id(root, "HEAD");
    run(
        root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},submodule"),
        ],
    );
    run(root, &["commit", "-qm", "Add gitlink"]);
    let (_data, view, cx) = open_view(&repo, cx);
    change_view(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("submodule"), OpenMode::Permanent, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| matches!(
        view.read(cx).files.tab().unwrap().document,
        Some(crate::snapshot::Document::Message(_))
    )));
    menu(cx, "File header", MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in Editor").is_none());
    assert_eq!(copy_path(cx), "submodule");
}

#[gpui::test]
fn short_documents_and_file_tree_keep_the_preview_and_selection(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "before").unwrap();
    fs::write(root.join("empty.txt"), "").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("a.txt"), "first\nlast").unwrap();
    commit(root, "short file");
    let (_data, view, cx) = open_view(&repo, cx);
    change_view(cx);
    let blank = |cx: &mut VisualTestContext| {
        let pane = cx.debug_bounds("File pane").unwrap();
        point(pane.center().x, pane.bottom() - px(50.))
    };
    let open = |cx: &mut VisualTestContext, id| {
        let row = cx.debug_bounds(id).unwrap();
        cx.simulate_click(row.center(), Modifiers::default());
        cx.run_until_parked();
    };
    open(cx, "tracked-0");
    let below = blank(cx);
    secondary_click(cx, below, MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in File View").is_none());
    let target_line = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let menu = view.read(cx).diff_menu.as_ref().unwrap();
            menu.target.as_ref().unwrap().editor.as_ref().unwrap().line
        })
    };
    assert_eq!(target_line(cx), 2);
    assert_eq!(copy_path(cx), "a.txt");
    menu(cx, "code-0-0-source", MouseButton::Left);
    assert_eq!(target_line(cx), 1);
    cx.simulate_keystrokes("escape cmd-a");
    cx.run_until_parked();
    let tab = cx.update(|_, cx| view.read(cx).files.preview_tab.unwrap());
    secondary_click(cx, below, MouseButton::Left);
    cx.simulate_keystrokes("up enter");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "first\nlast"
    );
    for button in [MouseButton::Right, MouseButton::Left] {
        cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into())));
        menu(cx, "File header", button);
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
            "keep"
        );
        assert_eq!(copy_path(cx), "a.txt");
        menu(cx, "tracked-1", button);
        assert_eq!(copy_path(cx), "empty.txt");
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.files.tab().unwrap().id, tab);
            assert_eq!(v.files.preview_tab, Some(tab));
            assert_eq!(v.files.tabs.len(), 1);
            assert_eq!(v.selected_code().as_deref(), Some("first\nlast"));
        });
    }
    open(cx, "tracked-1");
    secondary_click(cx, below, MouseButton::Right);
    assert_eq!(copy_path(cx), "empty.txt");
}

#[gpui::test]
fn diff_tree_actions_target_the_clicked_file_without_changing_the_diff(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, cx);
    change_view(cx);
    let preview = cx.debug_bounds("tracked-0").unwrap();
    cx.simulate_click(preview.center(), Modifiers::default());
    cx.run_until_parked();
    let preview = cx.update(|_, cx| view.read(cx).files.preview_tab.unwrap());
    change_view(cx);
    cx.simulate_keystrokes("cmd-a");
    cx.run_until_parked();
    let before = cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.active_file,
            v.scroll.logical_scroll_top(),
            v.selected_code().unwrap(),
        )
    });
    menu(cx, "card-title-0", MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in File View").is_none());
    cx.simulate_keystrokes("escape");
    menu(cx, "sidebar-2", MouseButton::Left);
    assert_eq!(copy_path(cx), "file02.txt");
    menu(cx, "sidebar-2", MouseButton::Right);
    let item = cx.debug_bounds("Context Open in File View").unwrap();
    cx.simulate_click(item.center(), Modifiers::default());
    advance_animation(cx, WORKSPACE_MS);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled);
        assert_eq!(v.files.tab().unwrap().path, Path::new("file02.txt"));
        assert_eq!(v.files.preview_tab, Some(preview));
        assert_eq!(v.files.tabs.len(), 2);
        v.document_scroll().scroll_to(ListOffset {
            item_ix: 7,
            offset_in_item: px(3.),
        });
    });
    change_view(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.active_file, before.0);
        assert_eq!(v.scroll.logical_scroll_top().item_ix, before.1.item_ix);
        assert_eq!(v.selected_code().unwrap(), before.2);
    });
    menu(cx, "sidebar-2", MouseButton::Right);
    cx.simulate_keystrokes("down down enter");
    advance_animation(cx, WORKSPACE_MS);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        assert_eq!(v.document_scroll().logical_scroll_top().item_ix, 7);
    });
    change_view(cx);
    menu(cx, "sidebar-0", MouseButton::Right);
    cx.simulate_keystrokes("down down enter");
    advance_animation(cx, WORKSPACE_MS);
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tab().unwrap().id, preview);
        assert_eq!(files.preview_tab, None);
        assert_eq!(files.tabs.len(), 2);
    });
}

#[gpui::test]
fn code_and_gutters_open_the_renamed_source_at_the_paired_line(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let body = (1..=200)
        .map(|n| format!("original {n}\n"))
        .collect::<String>();
    fs::write(root.join("old.txt"), &body).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::remove_file(root.join("old.txt")).unwrap();
    fs::write(
        root.join("new.txt"),
        format!(
            "{}{}",
            "inserted\n".repeat(30),
            body.replace("original 42\n", "  original 42\n")
                .replace("original 100\n", "edited 100\n")
                .replace("original 150\n", "")
        ),
    )
    .unwrap();
    commit(root, "move and edit");
    let (_data, view, cx) = open_view(&repo, cx);
    for split in [true, false] {
        for (side, target, expected, id) in [
            (Side::Base, 100, 130, "gutter-0-base-100"),
            (Side::Source, 130, 130, "gutter-0-source-130"),
            (Side::Base, 150, 180, "gutter-0-base-150"),
        ] {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.state.show_whitespace = split;
                    v.switch_layout(split, cx);
                    let file = &v.review.files[0];
                    assert_eq!(file.status, 'R');
                    let row = file
                        .lines
                        .iter()
                        .position(|l| side.number(l) == Some(target))
                        .unwrap();
                    v.jump(0, Some(row), cx);
                })
            });
            cx.run_until_parked();
            let top = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top());
            if target == 150 {
                // Control-click the actual deleted text, skipping both gutters.
                let gutter = cx.debug_bounds(id).unwrap();
                secondary_click(
                    cx,
                    point(gutter.right() + px(62.), gutter.center().y),
                    MouseButton::Left,
                );
            } else {
                menu(cx, id, MouseButton::Right);
            }
            cx.update(|_, cx| {
                let v = view.read(cx);
                let editor = v
                    .diff_menu
                    .as_ref()
                    .unwrap()
                    .target
                    .as_ref()
                    .unwrap()
                    .editor
                    .as_ref()
                    .unwrap();
                assert_eq!(editor.line, expected);
                assert_eq!(editor.path, Path::new("new.txt"));
            });
            cx.simulate_keystrokes("down down enter");
            advance_animation(cx, WORKSPACE_MS);
            cx.update(|_, cx| {
                let v = view.read(cx);
                assert!(v.files.enabled);
                assert_eq!(v.files.tab().unwrap().path, Path::new("new.txt"));
                let line = v.document_scroll().bounds_for_item(expected - 1).unwrap();
                let viewport = v.document_scroll().viewport_bounds();
                assert!(
                    (viewport.center().y - line.center().y).abs() < px(12.),
                    "split={split} side={side:?} line={line:?}, viewport={viewport:?}, scroll={:?}",
                    v.document_scroll().logical_scroll_top()
                );
                assert!(v.selection.is_none());
                v.document_scroll().scroll_to(ListOffset::default());
            });
            change_view(cx);
            assert_eq!(
                cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top().item_ix),
                top.item_ix
            );
        }
    }
    // A differing checkout lets us inspect the path and line before launching an editor.
    run(root, &["switch", "-q", "main"]);
    fs::write(root.join("new.txt"), "local version\n").unwrap();
    let expected = (root.join("new.txt").canonicalize().unwrap(), 130);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let line = v.review.files[0]
                .lines
                .iter()
                .position(|l| l.old == Some(100))
                .unwrap();
            let start = Pos {
                file: 0,
                side: Side::Base,
                line,
                byte: 0,
            };
            let end = Pos { byte: 1, ..start };
            v.selection = Some((start, end));
            let note = Note::from_range(&v.review, start, end).unwrap();
            let outdated = crate::editor::EditorTarget::from_note(&v.review, &note, None).unwrap();
            assert_eq!(outdated.path, Path::new("new.txt"));
            assert_eq!(outdated.line, 1);
            v.state.notes = vec![note];
            v.anchors();
            v.open_file(0, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).editor_warning.clone()),
        Some(expected.clone())
    );
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_note_file(0, cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).editor_warning.clone()),
        Some(expected)
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
}

#[gpui::test]
fn tree_menu_opens_images_and_binary_files_but_only_copies_deleted_paths(
    cx: &mut gpui::TestAppContext,
) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "deleted").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::remove_file(root.join("a.txt")).unwrap();
    fs::write(root.join("binary.bin"), b"\0\x01").unwrap();
    fs::write(root.join("image.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="60"><circle cx="25" cy="30" r="20"/></svg>"#).unwrap();
    commit(root, "change files");
    let (_data, view, cx) = open_view(&repo, cx);
    assert!(cx.debug_bounds("open-file-0").is_none());
    assert!(cx.debug_bounds("add-file-note-0").is_some());
    for id in [
        "sidebar-0",
        "card-title-0",
        "gutter-0-base-1",
        "code-0-0-base",
    ] {
        menu(cx, id, MouseButton::Right);
        assert!(cx.debug_bounds("Context Open in File View").is_none());
        assert!(cx.debug_bounds("Context Open in Editor").is_none());
        cx.simulate_keystrokes("enter");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
            "a.txt"
        );
    }
    let code = cx.debug_bounds("code-0-0-base").unwrap().center();
    interactions::click_count(cx, code, 3);
    secondary_click(cx, code, MouseButton::Right);
    for action in ["Context Find", "Context Add Note", "Context Copy"] {
        assert!(cx.debug_bounds(action).is_some(), "{action}");
    }
    cx.simulate_keystrokes("escape");
    for (id, path) in [("sidebar-1", "binary.bin"), ("sidebar-2", "image.svg")] {
        menu(cx, id, MouseButton::Right);
        cx.simulate_keystrokes("down down enter");
        advance_animation(cx, WORKSPACE_MS);
        cx.update(|_, cx| {
            let files = &view.read(cx).files;
            let tab = files.tab().unwrap();
            assert_eq!(tab.path, Path::new(path));
            if path == "binary.bin" {
                assert!(matches!(
                    tab.document,
                    Some(crate::snapshot::Document::Binary)
                ));
            } else {
                assert!(tab.preview().is_some());
            }
        });
        menu(cx, "File header", MouseButton::Right);
        assert!(cx.debug_bounds("Context Open in Editor").is_some());
        assert_eq!(copy_path(cx), path);
        change_view(cx);
    }
}

#[gpui::test]
fn incoming_tree_opens_only_after_the_requested_comparison_succeeds(cx: &mut gpui::TestAppContext) {
    let first = panels::comparison(1);
    let second = panels::comparison(3);
    let (_data, view, cx) = open_view(&first, cx);
    let start = |cx: &mut VisualTestContext, root: &Path| {
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.comparison_gate = Some(gate);
                v.open_checkout(root.into(), cx);
            })
        });
        cx.run_until_parked();
        menu(cx, "sidebar-2", MouseButton::Right);
        assert_eq!(copy_path(cx), "file02.txt");
        menu(cx, "sidebar-2", MouseButton::Right);
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        assert!(cx.update(|_, cx| !view.read(cx).files.enabled));
        release
    };
    drop(start(cx, second.path()));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| !view.read(cx).files.enabled && !view.read(cx).error.is_empty()));
    let third = panels::comparison(4);
    let stale = start(cx, third.path());
    let ready = start(cx, second.path());
    stale.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.update(|_, cx| !view.read(cx).files.enabled));
    ready.try_send(()).unwrap();
    cx.run_until_parked();
    advance_animation(cx, WORKSPACE_MS);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled);
        assert_eq!(v.review.root, second.path().canonicalize().unwrap());
        assert_eq!(v.files.tab().unwrap().path, Path::new("file02.txt"));
        assert!(v.files.text().is_some());
    });
}

#[gpui::test]
fn reveal_all_lines_only_expands_the_clicked_file(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Row;
    let repo = repository();
    let root = repo.path();
    let text = (1..=120).map(|i| format!("line {i}\n")).collect::<String>();
    let paths = [root.join("a.txt"), root.join("b.txt")];
    for path in &paths {
        fs::write(path, &text).unwrap();
    }
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    for path in &paths {
        fs::write(
            path,
            text.replace("line 25\n", "one\n")
                .replace("line 90\n", "two\n"),
        )
        .unwrap();
    }
    commit(root, "changes");
    let (_data, view, cx) = open_view(&repo, cx);
    let whitespace = cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.rows
                .iter()
                .filter(|r| matches!(r, Row::Gap(0, _)))
                .count(),
            3
        );
        v.state.show_whitespace
    });
    menu(cx, "card-title-0", MouseButton::Right);
    let item = cx.debug_bounds("Context Reveal all lines").unwrap();
    cx.simulate_click(item.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.state.show_whitespace, whitespace);
        assert!(!v.rows.iter().any(|r| matches!(r, Row::Gap(0, _))));
        assert_eq!(
            v.rows
                .iter()
                .filter(|r| matches!(r, Row::Gap(1, _)))
                .count(),
            3
        );
    });
}

#[gpui::test]
fn no_editors_keeps_internal_navigation_and_copying(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Page;
    let repo = repository();
    fs::write(repo.path().join("base.txt"), "base").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(repo.path().join("file00.txt"), "new file\n").unwrap();
    commit(repo.path(), "add a file");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.discover_editors = Vec::new;
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
        })
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("Setting value No supported editors found")
            .is_some()
    );
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.active_editor().is_none());
            v.close_panel(w, cx);
            v.panel_slide.finish();
            let request = v.editor_request;
            v.open_file(0, cx);
            assert_eq!(request, v.editor_request);
        })
    });
    cx.run_until_parked();
    for id in ["file-name-0", "code-0-0-source", "sidebar-0"] {
        menu(cx, id, MouseButton::Right);
        assert!(cx.debug_bounds("Context Open in Editor").is_none());
        assert!(cx.debug_bounds("Context Copy File Path").is_some());
        if id == "sidebar-0" {
            assert!(cx.debug_bounds("Context Open in File View").is_some());
            cx.simulate_keystrokes("down enter");
            advance_animation(cx, WORKSPACE_MS);
        } else {
            cx.simulate_keystrokes("enter");
            assert_eq!(
                cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
                "file00.txt"
            );
        }
    }
    assert!(cx.update(|_, cx| view.read(cx).files.enabled));
    assert!(cx.debug_bounds("Open source file").is_none());
    menu(cx, "File header", MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in Editor").is_none());
    cx.simulate_keystrokes("enter");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "file00.txt"
    );
}

#[gpui::test]
fn tab_menu_preserves_preview_and_reopen_order(app: &mut gpui::TestAppContext) {
    use super::groups::click;
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, app);
    change_view(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Permanent, cx);
            v.open_snapshot_file(Path::new("file01.txt"), OpenMode::Preview, cx);
            v.open_snapshot_file(Path::new("file02.txt"), OpenMode::Permanent, cx);
        })
    });
    advance_animation(cx, 0);
    let paths = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .files
                .tabs
                .iter()
                .map(|t| t.path.display().to_string())
                .collect::<Vec<_>>()
        })
    };
    let original = ["file00.txt", "file01.txt", "file02.txt"];
    menu(cx, "tab-file01.txt", MouseButton::Left);
    advance_animation(cx, 200);
    groups::assert_tab_menu_layout(cx);
    click(cx, "Context Close Others");
    advance_animation(cx, 200);
    assert_eq!(paths(cx), original);
    keyboard::press(cx, "escape");
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.active, Some(2));
        assert_eq!(files.preview_tab, Some(files.tabs[1].id));
    });
    groups::menu(cx, "tab-file01.txt");
    click(cx, "Context Close Others");
    advance_animation(cx, 200);
    click(cx, "Close Others");
    assert_eq!(paths(cx), ["file01.txt"]);
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.preview_tab, Some(files.tab().unwrap().id));
    });
    keyboard::press(cx, "cmd-shift-t");
    keyboard::press(cx, "cmd-shift-t");
    assert_eq!(paths(cx), original);
    groups::menu(cx, "tab-file00.txt");
    click(cx, "Context Close All");
    advance_animation(cx, 200);
    assert_eq!(paths(cx), original);
    click(cx, "Close All");
    assert!(paths(cx).is_empty());
    assert!(cx.update(|_, cx| view.read(cx).files.enabled));
    for _ in 0..3 {
        keyboard::press(cx, "cmd-shift-t");
    }
    assert_eq!(paths(cx), original);
}

#[gpui::test]
fn tab_menu_uses_actual_count_and_rejects_stale_file_actions(app: &mut gpui::TestAppContext) {
    use super::groups::{click, menu};
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, app);
    change_view(cx);
    let open = |cx: &mut VisualTestContext, path: &str| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(Path::new(path), OpenMode::Permanent, cx)
            })
        });
        advance_animation(cx, 0);
    };
    open(cx, "file00.txt");
    open(cx, "file01.txt");
    menu(cx, "tab-file00.txt");
    click(cx, "Context Close All");
    advance_animation(cx, 200);
    open(cx, "file02.txt");
    assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));
    menu(cx, "tab-file01.txt");
    click(cx, "Context Close");
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tabs.len(), 2);
        assert_eq!(files.tab().unwrap().path, Path::new("file02.txt"));
    });
    menu(cx, "tab-file00.txt");
    click(cx, "Context Close Others");
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tabs.len(), 1);
        assert_eq!(files.tab().unwrap().path, Path::new("file00.txt"));
    });
    menu(cx, "tab-file00.txt");
    click(cx, "Context Close Others");
    assert!(cx.debug_bounds("Context Close All").is_some());
    click(cx, "Context Close All");
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
}
