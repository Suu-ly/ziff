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
    assert_eq!(
        cx.update(|_, cx| view.read(cx).diff_menu.as_ref().unwrap().target.line),
        2
    );
    assert_eq!(copy_path(cx), "a.txt");
    menu(cx, "code-0-0-source", MouseButton::Left);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).diff_menu.as_ref().unwrap().target.line),
        1
    );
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
                let editor = &v.diff_menu.as_ref().unwrap().target;
                assert_eq!(editor.line, target);
                assert_eq!(
                    editor.path,
                    Path::new(if side == Side::Base {
                        "old.txt"
                    } else {
                        "new.txt"
                    })
                );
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
}

#[gpui::test]
fn tree_menu_opens_images_and_binary_files_but_uses_the_base_for_deletions(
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
    let (data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0", MouseButton::Right);
    assert!(cx.debug_bounds("Context Open in File View").is_none());
    let deleted = cx.update(|_, cx| {
        view.read(cx)
            .diff_menu
            .as_ref()
            .unwrap()
            .target
            .resolve(data.path())
            .unwrap()
    });
    assert_eq!(fs::read_to_string(deleted).unwrap(), "deleted");
    assert_eq!(copy_path(cx), "a.txt");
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
