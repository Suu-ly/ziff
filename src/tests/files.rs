use super::*;
use crate::{
    navigation::{Entry, PickerKind, RefSide},
    snapshot::Document,
    viewer::{Page, Viewer},
};
use gpui::{ListOffset, Modifiers, VisualTestContext, prelude::*, px, size};

fn click(cx: &mut VisualTestContext, id: &'static str, shift: bool) {
    let bounds = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"));
    cx.simulate_click(
        bounds.center(),
        Modifiers {
            shift,
            ..Default::default()
        },
    );
    cx.run_until_parked();
}

#[test]
fn sidebar_reveal_tracks_visible_rows_through_collapses() {
    let mut tree = crate::navigation::FileTree::default();
    let path = Path::new("a/b/same.rs");
    tree.install(crate::navigation::PreparedTree::from_paths(
        [path, Path::new("a/other.rs"), Path::new("root.rs")].into_iter(),
        &Default::default(),
    ));
    assert_eq!(tree.visible_row(0), None);
    assert_eq!(tree.visible_row(2), Some(1));
    assert_eq!(tree.reveal(0, path), Some(2));
    assert_eq!(tree.visible_row(2), Some(4));
    tree.toggle(Path::new("a/b"));
    assert_eq!(tree.visible_row(0), None);
    assert_eq!(tree.visible_row(2), Some(3));
    assert_eq!(tree.reveal(0, path), Some(2));
    assert_eq!(tree.reveal(0, path), Some(2));
    tree.install(Default::default());
    assert_eq!(tree.reveal(0, path), None);
}

// Layout bounds alone cannot detect rows showing through a translucent header.
fn diff_row_clip_top(
    view: &gpui::Entity<Viewer>,
    pane: gpui::Bounds<gpui::Pixels>,
    cx: &mut VisualTestContext,
) -> gpui::Pixels {
    use gpui::{Context, Entity, Pixels, Window, canvas, div};
    use std::{cell::Cell, rc::Rc};

    struct Probe {
        view: Entity<Viewer>,
        top: Rc<Cell<Option<Pixels>>>,
    }
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let top = self.top.clone();
            let rows = div().child(canvas(
                |_, _, _| (),
                move |_, _, w, _| top.set(Some(w.content_mask().bounds.top())),
            ));
            self.view
                .update(cx, |v, cx| v.with_diff_overlays(rows, cx).size_full())
        }
    }
    let top = Rc::default();
    cx.draw(
        pane.origin,
        pane.size.map(gpui::AvailableSpace::Definite),
        |_, cx| {
            gpui::AnyView::from(cx.new(|_| Probe {
                view: view.clone(),
                top: Rc::clone(&top),
            }))
        },
    );
    top.get().unwrap()
}

#[gpui::test]
fn workspace_slide_keeps_the_divider_panels_and_viewports_independent(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{ScrollDelta, ScrollWheelEvent, point};
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "old").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("a.txt"), "updated line\n".repeat(400)).unwrap();
    fs::write(root.join("b.txt"), "another file").unwrap();
    commit(root, "changed text");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1740.), px(860.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.invoke_find(w, cx);
        })
    });
    finish_transition(cx, crate::motion::PANEL_DURATION);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.scroll.scroll_to(ListOffset {
                item_ix: 12,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let fixed = [
        "Workspace view switcher",
        "Diff view",
        "File view",
        "Diff mode icon",
        "File mode icon",
        "Resize indicator",
        "Docked panel",
        "Find box",
    ];
    let chrome = fixed.map(|id| cx.debug_bounds(id).expect(id));
    let diff = cx.debug_bounds("Diff pane").unwrap();
    let sticky = cx.debug_bounds("sticky-0").unwrap();
    let row = cx.debug_bounds("sidebar-0").unwrap();
    let saved = cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top());

    click(cx, "Diff view", false);
    assert!(cx.debug_bounds("Workspace slide").is_none());
    assert!(!cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    click(cx, "File view", false);
    let entering = cx.debug_bounds("File pane").unwrap();
    assert_eq!(entering.size, diff.size);
    assert_eq!(entering.left(), diff.left() + px(30.));
    advance_animation(cx, 60);
    let moving_diff = cx.debug_bounds("Diff pane").unwrap();
    let left = moving_diff.left();
    let right = cx.debug_bounds("File pane").unwrap().left();
    let slide = cx.debug_bounds("Workspace slide").unwrap();
    assert_eq!(slide.top(), diff.top());
    assert_eq!(slide.left(), px(0.));
    assert_eq!(slide.right(), px(1740.));
    assert_eq!(slide.bottom(), px(860.));
    // The slide spans the workspace, including the pinned header.
    assert_eq!(slide.intersect(&moving_diff), moving_diff);
    let moving_header = cx.debug_bounds("sticky-0").unwrap();
    assert_eq!(moving_header.left() - sticky.left(), left - diff.left());
    assert_eq!(moving_header.top(), sticky.top());
    assert_eq!(
        diff_row_clip_top(&view, moving_diff, cx),
        moving_header.bottom()
    );
    assert!((left - diff.left() + px(5.84)).abs() < px(0.51));
    assert_eq!(right - left, px(30.));
    assert_eq!(
        cx.debug_bounds("sidebar-0").unwrap().left() - row.left(),
        left - diff.left()
    );
    assert_eq!(
        cx.debug_bounds("tracked-0").unwrap().left() - row.left(),
        right - diff.left()
    );
    assert_eq!(fixed.map(|id| cx.debug_bounds(id).expect(id)), chrome);

    // Clicking the sliver of the departing tree cannot navigate either mode.
    let old_row = cx.debug_bounds("sidebar-1").unwrap();
    cx.simulate_click(point(px(8.), old_row.center().y), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled && v.files.tabs.is_empty());
        assert_eq!(v.active_file, Some(0));
    });

    // The outgoing Diff is still visible here. Its list must ignore wheel events.
    cx.simulate_event(ScrollWheelEvent {
        position: point(diff.left() + px(3.), diff.center().y),
        delta: ScrollDelta::Pixels(point(px(0.), px(-160.))),
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let offset = view.read(cx).scroll.logical_scroll_top();
        assert_eq!(
            (offset.item_ix, offset.offset_in_item),
            (saved.item_ix, saved.offset_in_item)
        );
    });
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("Diff pane").unwrap().left(), left);
    assert_eq!(cx.debug_bounds("File pane").unwrap().left(), right);
    assert_eq!(cx.debug_bounds("Workspace slide"), Some(slide));
    assert_eq!(fixed.map(|id| cx.debug_bounds(id).expect(id)), chrome);
    advance_animation(cx, WORKSPACE_MS);
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), diff);
    assert!(!cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));

    click(cx, "File view", false);
    advance_animation(cx, WORKSPACE_MS / 2);
    assert_eq!(cx.debug_bounds("Workspace slide"), Some(slide));
    let moving_file = cx.debug_bounds("File pane").unwrap();
    assert_eq!(slide.intersect(&moving_file), moving_file);
    click(cx, "tracked-0", false);
    advance_animation(cx, WORKSPACE_MS / 2 - 1);
    assert!(cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    advance_animation(cx, 1);
    assert!(!cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    assert_eq!(cx.debug_bounds("File pane").unwrap(), diff);
    assert_eq!(fixed.map(|id| cx.debug_bounds(id).expect(id)), chrome);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tab().unwrap().path, Path::new("a.txt"));
    });

    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, 25);
    assert!(cx.debug_bounds("File pane").unwrap().left() > diff.left());
    assert!(cx.debug_bounds("Diff pane").unwrap().left() < diff.left());
    advance_animation(cx, WORKSPACE_MS - 25);
    assert!(!cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    assert_eq!(cx.debug_bounds("Diff pane").unwrap(), diff);
}

#[gpui::test]
fn workspace_slide_crosses_the_divider_without_moving_its_hit_target(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{MouseButton, point};
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "before").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("a.txt"), "after").unwrap();
    commit(root, "changed");
    let (_data, view, cx) = open_view(&repo, cx);
    let divider = cx.debug_bounds("Resize sidebar").unwrap();
    let initial_width = cx.update(|_, cx| px(view.read(cx).state.sidebar_width));
    assert_eq!(divider.left(), initial_width + px(2.));
    click(cx, "File view", false);
    advance_animation(cx, 12);
    let row = cx.debug_bounds("tracked-0").unwrap();
    let grip = point(divider.center().x, row.center().y);
    assert!(row.contains(&grip));
    let end = point(grip.x + px(20.), grip.y);
    cx.simulate_mouse_move(grip, None, Default::default());
    cx.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_some()));
    cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
    assert_eq!(
        cx.update(|_, cx| px(view.read(cx).state.sidebar_width)),
        initial_width + px(20.)
    );
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_none()));
    let moved = cx.debug_bounds("Resize sidebar").unwrap();
    assert_eq!(moved.left(), divider.left() + px(20.));
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));

    // A translated element can have the right bounds but still be clipped.
    // Hit-test the portion of the incoming tree over the document.
    let row = cx.debug_bounds("tracked-0").unwrap();
    let over_document = point(row.right() - px(4.), row.center().y);
    assert!(over_document.x > moved.right());
    cx.simulate_click(over_document, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 1);
    advance_animation(cx, WORKSPACE_MS);

    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, 12);
    let title = cx.debug_bounds("card-title-0").unwrap();
    let over_tree = point(title.left() + px(15.), title.center().y);
    assert!(over_tree.x < moved.left());
    cx.simulate_click(over_tree, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).collapsed.contains(&0)));
    assert_eq!(cx.debug_bounds("Resize sidebar").unwrap(), moved);
    advance_animation(cx, WORKSPACE_MS);

    // Narrowing the window mid-drag must release the grip without losing
    // the preferred width. GPUI can retain stale bounds for a removed handle.
    cx.simulate_mouse_down(moved.center(), MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_some()));
    cx.simulate_resize(size(px(620.), px(700.)));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_none()));
    cx.simulate_mouse_up(moved.center(), MouseButton::Left, Default::default());
    let diff = cx.debug_bounds("Diff pane").unwrap();
    assert_eq!(diff.left(), px(232.));
    assert_eq!(diff.size.width, px(416.));
    assert_eq!(
        cx.debug_bounds("Document viewport").unwrap().right(),
        px(608.)
    );
    assert!(cx.debug_bounds("sidebar-0").unwrap().right() < diff.left());
    let old_grip = point(px(227.), diff.center().y);
    cx.simulate_mouse_down(old_grip, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).resize_start.is_none()));
    cx.simulate_mouse_up(old_grip, MouseButton::Left, Default::default());
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, 25);
    assert_eq!(cx.debug_bounds("File pane").unwrap().size, diff.size);
    advance_animation(cx, WORKSPACE_MS - 25);
    assert_eq!(cx.debug_bounds("File pane").unwrap(), diff);
    assert!(cx.debug_bounds("tracked-0").unwrap().right() < diff.left());
    cx.simulate_resize(size(px(1220.), px(900.)));
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("Resize sidebar").unwrap().left(),
        moved.left()
    );
    assert_eq!(
        cx.update(|_, cx| px(view.read(cx).state.sidebar_width)),
        initial_width + px(20.)
    );
}

#[gpui::test]
fn narrow_documents_keep_their_width_and_visible_scrollbars(cx: &mut gpui::TestAppContext) {
    use gpui::{MouseButton, point};
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.side = false;
            v.state.animations.workspace = false;
            for _ in 0..6 {
                v.change_zoom(1, w, cx);
            }
        })
    });
    cx.run_until_parked();
    cx.simulate_resize(size(px(850.), px(900.)));
    cx.run_until_parked();
    for (files, pane) in [(false, "Diff pane"), (true, "File pane")] {
        if files {
            cx.simulate_keystrokes("cmd-d");
            cx.run_until_parked();
            click(cx, "tracked-0", false);
        }
        let doc = cx.debug_bounds(pane).unwrap();
        let viewport = cx.debug_bounds("Document viewport").unwrap();
        assert_eq!(doc.left(), px(464.));
        assert_eq!(doc.size.width, px(802.));
        assert_eq!(viewport.right(), px(826.));
        assert!(doc.right() > px(850.));
        if files {
            // Move off the first line to show the thumb, then drag it
            // at the right edge of the visible part of the source file.
            let scroll = cx.update(|_, cx| view.read(cx).document_scroll().clone());
            scroll.scroll_by(px(40.));
            advance_animation(cx, 16);
            let list = scroll.viewport_bounds();
            let start = point(viewport.right() - px(8.), list.top() + px(24.));
            let end = point(start.x, list.bottom() - px(12.));
            cx.simulate_mouse_move(start, None, Default::default());
            cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
            cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            cx.run_until_parked();
            assert!(scroll.logical_scroll_top().item_ix > 10);
        } else {
            assert_eq!(
                cx.debug_bounds("Diff gutter").unwrap().left(),
                viewport.right()
            );
        }
        cx.simulate_keystrokes("cmd-b");
        cx.run_until_parked();
        let centered = cx.debug_bounds(pane).unwrap();
        assert_eq!(centered.size, doc.size);
        assert_eq!(centered.left(), px(24.));
        assert_eq!(centered.right(), px(826.));
        cx.simulate_keystrokes("cmd-b");
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds(pane).unwrap(), doc);
    }
}

#[gpui::test]
fn workspace_slide_preserves_note_layout_and_draft(cx: &mut gpui::TestAppContext) {
    use gpui::{Bounds, EntityInputHandler, Pixels, ScrollDelta, ScrollWheelEvent, Size, point};
    #[derive(Debug, PartialEq)]
    struct DraftLayout {
        field_size: Size<Pixels>,
        top: Pixels,
        actions_top: Pixels,
        visible_top: Pixels,
        text_range: Bounds<Pixels>,
    }

    let repo = repository();
    let root = repo.path();
    fs::write(root.join("base.txt"), "before").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("note.txt"), "after").unwrap();
    commit(root, "changed");
    let (_data, view, cx) = open_view(&repo, cx);
    let start = Pos {
        file: 0,
        side: Side::Source,
        line: 0,
        byte: 0,
    };
    let note = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.begin_range_note((start, Pos { byte: 3, ..start }), w, cx);
            v.ui.note.clone()
        })
    });
    let measure = |cx: &mut VisualTestContext| {
        let fields = cx.debug_bounds("Note editor fields").unwrap();
        let actions = cx.debug_bounds("Note editor actions").unwrap();
        let pane = cx.debug_bounds("Diff pane").unwrap();
        // Measure both the field viewport and the shaped text in local coordinates
        // so the horizontal slide cancels out.
        let viewport = cx.debug_bounds("Note text input viewport").unwrap();
        let content = cx.debug_bounds("Note text input content").unwrap();
        let (visible_top, text_range) = cx.update(|w, cx| {
            note.update(cx, |input, cx| {
                let end = input.value().encode_utf16().count();
                let mut bounds = |range| {
                    input
                        .bounds_for_range(range, Default::default(), w, cx)
                        .unwrap()
                };
                (bounds(0..0).top(), bounds(end.saturating_sub(3)..end))
            })
        });
        DraftLayout {
            field_size: fields.size,
            top: fields.top() - pane.top(),
            actions_top: actions.top() - fields.top(),
            visible_top: viewport.top() - content.top() + visible_top,
            text_range,
        }
    };
    for (zoom_step, text) in [
        (0, String::new()),
        (
            1,
            format!("{}\nsecond line", "wrap this comment ".repeat(5)),
        ),
        (1, "scroll this draft\n".repeat(12) + "end"),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| v.change_zoom(zoom_step, w, cx));
            note.update(cx, |input, cx| {
                input.set_value(text.clone(), w, cx);
                input.focus(w, cx);
            });
        });
        cx.run_until_parked();
        if text.lines().count() > 6 {
            let fields = cx.debug_bounds("Note editor fields").unwrap();
            cx.simulate_event(ScrollWheelEvent {
                position: fields.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-80.))),
                ..Default::default()
            });
            cx.run_until_parked();
        }
        let before = measure(cx);
        let line_height = cx.update(|_, cx| view.read(cx).state.zoom.px(20.));
        assert_eq!(before.text_range.size.height, line_height);
        if text.lines().count() > 6 {
            assert!(before.visible_top > px(0.), "the draft should be scrolled");
        } else if !text.is_empty() {
            assert!(
                before.text_range.top() >= line_height * 2.,
                "the draft should wrap"
            );
        }
        click(cx, "File view", false);
        advance_animation(cx, 25);
        let slide = cx.debug_bounds("Workspace slide").unwrap();
        let editor = cx.debug_bounds("Diff note editor").unwrap();
        assert_eq!(slide.intersect(&editor), editor);
        assert_eq!(measure(cx), before);
        click(cx, "Note editor fields", false);
        assert!(!cx.update(|w, cx| note.read(cx).focus_handle(cx).is_focused(w)));
        cx.simulate_keystrokes("tab");
        assert!(!cx.update(|w, cx| note.read(cx).focus_handle(cx).is_focused(w)));
        if !text.is_empty() {
            advance_animation(cx, WORKSPACE_MS - 25);
        }
        cx.simulate_keystrokes("cmd-d");
        advance_animation(cx, 20);
        assert!(!cx.update(|_, cx| view.read(cx).files.enabled));
        assert_eq!(measure(cx), before);
        advance_animation(cx, WORKSPACE_MS);
        assert_eq!(measure(cx), before);
        cx.update(|_, cx| {
            assert!(view.read(cx).inline_draft.is_some());
            assert_eq!(note.read(cx).value().as_str(), text);
        });
    }
}

#[gpui::test]
fn workspace_slide_survives_resize_and_ends_on_comparison_replacement(
    cx: &mut gpui::TestAppContext,
) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "one").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("a.txt"), "two").unwrap();
    commit(root, "changed");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.toggle_sidebar(w, cx);
            v.change_zoom(1, w, cx);
            v.change_zoom(1, w, cx);
        })
    });
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let original = cx.debug_bounds("Diff pane").unwrap();
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, 75);
    let diff = cx.debug_bounds("Diff pane").unwrap();
    let file = cx.debug_bounds("File pane").unwrap();
    assert_eq!(diff.left(), original.left() - px(15.));
    assert!((file.left() - diff.left() - px(37.5)).abs() <= px(0.5));
    cx.simulate_resize(size(px(760.), px(560.)));
    cx.run_until_parked();
    let resized = cx.debug_bounds("File pane").unwrap();
    assert_eq!(cx.debug_bounds("Diff pane").unwrap().size, resized.size);
    assert!(resized.size.width < original.size.width);
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled && v.pending.is_none() && v.error.is_empty());
        assert!(!v.workspace.has_outgoing());
    });
    assert_eq!(
        cx.debug_bounds("File pane").unwrap().left(),
        original.left()
    );
}

#[gpui::test]
fn diff_guides_skip_the_selected_and_hovered_files(cx: &mut gpui::TestAppContext) {
    check_indent_guides(cx, false);
}

#[gpui::test]
fn files_guides_skip_the_selected_file_and_hovered_folder(cx: &mut gpui::TestAppContext) {
    check_indent_guides(cx, true);
}

fn check_indent_guides(cx: &mut gpui::TestAppContext, files: bool) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("base.txt"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::create_dir_all(root.join("src/nested")).unwrap();
    for name in ["a", "b", "nested/c", "nested/d"] {
        fs::write(root.join(format!("src/{name}.rs")), "fn sample() {}").unwrap();
    }
    commit(root, "nested files");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            if files {
                v.switch_view(true, w, cx);
                v.open_snapshot_file(Path::new("src/a.rs"), OpenMode::Permanent, cx);
                v.files.tree.toggle(Path::new("src/nested"));
            } else {
                v.jump(0, None, cx);
            }
        })
    });
    cx.run_until_parked();
    // Directories are sorted first. The nested children occupy rows 2 and 3,
    // followed by the selected a.rs at row 4 and b.rs at row 5.
    let hovered = if files {
        "folder-src/nested"
    } else {
        "sidebar-1"
    };
    let point = cx.debug_bounds(hovered).unwrap().center();
    cx.simulate_mouse_move(point, None, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-guide-4-0").is_none());
    assert_eq!(cx.debug_bounds("tree-guide-1-0").is_none(), files);
    assert_eq!(cx.debug_bounds("tree-guide-5-0").is_some(), files);
    let first = cx.debug_bounds("tree-guide-2-1").unwrap();
    let next = cx.debug_bounds("tree-guide-3-1").unwrap();
    assert_eq!(first.left(), next.left());
    assert_eq!(first.bottom(), next.top());
    assert_eq!(
        first.left() - cx.debug_bounds("tree-guide-2-0").unwrap().left(),
        px(8.)
    );
}

#[gpui::test]
fn hidden_tree_prepares_once_per_source_and_preserves_expansion(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}").unwrap();
    commit(root, "base");
    run(root, &["branch", "alternate"]);
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("src/b.rs"), "fn b() {}").unwrap();
    commit(root, "source");
    let (_data, view, cx) = open_view(&repo, cx);
    let (generation, sizes) = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.files.enabled && !v.files.listing && v.files.tabs.is_empty());
            assert_eq!(v.files.tree.matching_count, 2);
            assert_eq!(v.files.tree.visible_row(1), None);
            v.files.tree.toggle(Path::new("src"));
            let sizes = v.files.tree.row_sizes.clone();
            v.reload("topic".into(), "alternate".into(), cx);
            (v.files.generation, sizes)
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.target, "alternate");
        assert_eq!(v.files.generation, generation);
        assert!(std::rc::Rc::ptr_eq(&sizes, &v.files.tree.row_sizes));
    });
    fs::write(root.join("src/c.rs"), "fn c() {}").unwrap();
    commit(root, "next source");
    cx.update(|_, cx| view.update(cx, |v, cx| v.reload("topic".into(), "main".into(), cx)));
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.files.enabled && v.files.tabs.is_empty());
            assert_eq!(v.files.generation, generation + 1);
            assert_eq!(v.files.tree.visible_row(2), Some(3));
            let ready = v.files.tree.row_sizes.clone();
            v.switch_view(true, w, cx);
            assert!(!v.files.listing && std::rc::Rc::ptr_eq(&ready, &v.files.tree.row_sizes));
        })
    });
}

#[gpui::test]
fn slow_highlighting_keeps_the_same_readable_document(cx: &mut gpui::TestAppContext) {
    use std::{sync::Arc, time::Duration};
    let repo = repository();
    let path = Path::new("slow.rs");
    fs::write(repo.path().join(path), "fn old() {}").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    let content: String = (0..200).map(|i| format!("fn item_{i}() {{}}\n")).collect();
    fs::write(repo.path().join(path), content).unwrap();
    commit(repo.path(), "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(true, w, cx)));
    cx.run_until_parked();

    let (resume, gate) = async_channel::bounded(1);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.highlight_gate = Some(gate);
            v.open_snapshot_file(path, OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    let pane = cx.debug_bounds("File pane").unwrap();
    let spinner = cx.debug_bounds("File spinner").unwrap();
    assert_eq!(pane.center().x, spinner.center().x);
    assert_eq!(
        pane.center().y + px(crate::cards::HEADER_HEIGHT / 2.),
        spinner.center().y
    );

    cx.executor().advance_clock(Duration::from_millis(15));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.text().is_none()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    let file = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.files.tokens(0).is_empty());
            assert_eq!(v.files.text().unwrap().lines[0].text, "fn item_0() {}");
            v.search("item_99()", false, cx);
            let Some(Document::Text(file, _)) = &v.files.tab().unwrap().document else {
                panic!()
            };
            file.clone()
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.hits.len(), 1);
            v.document_scroll().scroll_to(ListOffset {
                item_ix: 90,
                offset_in_item: px(0.),
            });
            let at = Pos {
                file: 0,
                line: 99,
                side: Side::Source,
                byte: 3,
            };
            v.selection = Some((at, Pos { byte: 10, ..at }));
            cx.notify();
        })
    });
    cx.run_until_parked();
    resume.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(std::ptr::eq(Arc::as_ptr(&file), v.files.text().unwrap()));
        assert!(!v.files.tokens(0).is_empty());
        assert_eq!(v.document_scroll().logical_scroll_top().item_ix, 90);
        assert_eq!(v.hits.len(), 1);
        let (a, b) = v.selection.unwrap();
        assert_eq!(&file.lines[a.line].text[a.byte..b.byte], "item_99");
    });
}

#[gpui::test]
fn browse_pinned_source_and_preserve_tabs(cx: &mut gpui::TestAppContext) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    for dir in ["a", "b"] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::write(
            root.join(dir).join("same.rs"),
            format!("// {dir}\nfn stable() {{}}\n"),
        )
        .unwrap();
    }
    fs::write(root.join("binary"), [0, 1, 2]).unwrap();
    let filename = format!("{}-review.go", "very-long-name".repeat(8));
    fs::write(
        root.join(&filename),
        (0..100)
            .map(|i| format!("// line {i}\n"))
            .collect::<String>(),
    )
    .unwrap();
    fs::write(root.join("a/same.rs"), "// original\nfn stable() {}\n").unwrap();
    commit(root, "Original files");
    fs::write(root.join("a/same.rs"), "// a\nfn stable() {}\n").unwrap();
    run(
        root,
        &[
            "-c",
            "user.name=Alexandra Long Reviewer Name",
            "commit",
            "-qam",
            "Name the module",
        ],
    );
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("topic.kt"), "val topic = true\n").unwrap();
    commit(root, "Add topic");
    fs::remove_file(root.join("b/same.rs")).unwrap();
    fs::write(root.join("a/same.rs"), "fn newer() {}\n").unwrap();
    commit(root, "Replace tracked file");
    fs::write(root.join("a/same.rs"), "dirty local edits").unwrap();
    let worktrees = tempfile::tempdir().unwrap();
    let checkout = worktrees.path().join("pinned topic");
    run(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            checkout.to_str().unwrap(),
            "HEAD~",
        ],
    );
    let data = tempfile::tempdir().unwrap();
    State {
        preferences: crate::store::Preferences {
            repo: root.into(),
            exclude: "*.rs".into(),
            ..Default::default()
        },
        ..Default::default()
    }
    .save(data.path())
    .unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1220.), px(800.)));
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let id = v
                .picker
                .as_ref()
                .unwrap()
                .commits
                .iter()
                .position(|c| c.subject == "Add topic")
                .unwrap();
            v.choose_result(id, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let file = v
                .review
                .files
                .iter()
                .position(|f| f.name() == "topic.kt")
                .unwrap();
            let a = Pos {
                file,
                side: Side::Source,
                line: 0,
                byte: 0,
            };
            v.begin_range_note((a, Pos { byte: 3, ..a }), w, cx);
            v.ui.note
                .update(cx, |field, cx| field.set_value("unfinished comment", w, cx));
            v.open_panel(Page::Notes, w, cx);
        })
    });
    click(cx, "File view", false);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.review.pins.source.is_some());
        assert!(v.files.tab().is_none());
        assert_eq!(v.files.entries().len(), 5);
        assert!(
            v.files
                .tree
                .rows()
                .iter()
                .all(|r| !matches!(r.entry, Entry::Directory { expanded: true, .. }))
        );
    });
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
    assert!(cx.debug_bounds("Open source file").is_none());
    check_empty_file_layout(cx);
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.inline_draft.is_some());
            assert_eq!(v.ui.note.read(cx).value().as_str(), "unfinished comment");
            v.cancel_note(w, cx);
        })
    });
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    click(cx, "folder-a", false);
    click(cx, "tracked-0", false);
    let original_width = cx.update(|_, cx| view.read(cx).state.sidebar_width);
    for width in [220., 360., original_width] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.sidebar_width = width;
                cx.notify();
            })
        });
        cx.run_until_parked();
        let name = cx.debug_bounds("tracked-name-0").unwrap();
        let row = cx.debug_bounds("tracked-0").unwrap();
        assert_eq!(name.left() - row.left(), px(10. + 8. + 12. + 8.));
    }
    let editor = cx.debug_bounds("Open source file").unwrap();
    let pane = cx.debug_bounds("File pane").unwrap();
    assert_eq!(editor.right(), pane.right() - px(4.));
    assert_eq!(editor.top(), pane.top() + px(4.));
    let target = cx.update(|_, cx| view.read(cx).active_tab_editor_target().unwrap());
    assert_eq!(target.line, 1);
    assert_eq!(
        target.resolve().unwrap().canonicalize().unwrap(),
        checkout.join("a/same.rs").canonicalize().unwrap()
    );

    // GPUI reuses painted tabs on document-only frames without copying debug bounds.
    let draw_tab_geometry = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
        })
    };
    draw_tab_geometry(cx);
    let tab_bounds = cx.debug_bounds("tab-a/same.rs").unwrap();
    let glyph = cx.debug_bounds("tab-close-glyph-a/same.rs").unwrap();
    let close = cx.debug_bounds("close-a/same.rs").unwrap();
    assert_eq!(glyph.size, size(px(10.), px(10.)));
    assert_eq!(glyph.center(), close.center());
    assert_eq!(tab_bounds.right() - close.right(), px(6.));
    assert_eq!(close.top() - tab_bounds.top(), px(6.));
    assert_eq!(tab_bounds.bottom() - close.bottom(), px(6.));
    assert_eq!(
        close.left() - cx.debug_bounds("tab-label-a/same.rs").unwrap().right(),
        px(2.)
    );
    for font in crate::fonts::InterfaceFont::ALL {
        cx.update(|_, cx| view.update(cx, |v, cx| v.select_interface_font(font, cx)));
        cx.run_until_parked();
        draw_tab_geometry(cx);
        let text = cx.debug_bounds("tab-label-a/same.rs").unwrap();
        let icon = cx.debug_bounds("tab-icon-a/same.rs").unwrap();
        let close = cx.debug_bounds("close-a/same.rs").unwrap();
        assert_eq!(text.left() - icon.right(), px(6.));
        assert_eq!(text.size.height, px(16.));
        assert!((text.center().y - icon.center().y).abs() <= px(1.));
        assert!((text.center().y - close.center().y).abs() <= px(1.));
        for id in ["Diff mode icon", "File mode icon"] {
            assert_eq!(cx.debug_bounds(id).unwrap().size, icon.size);
        }
    }
    for (line, code) in ["code-0-0-source", "code-0-1-source", "code-0-2-source"]
        .into_iter()
        .enumerate()
    {
        let bounds = cx.debug_bounds(code).unwrap();
        for y in [
            bounds.top() - px(1.),
            bounds.center().y,
            bounds.bottom() + px(1.),
        ] {
            cx.simulate_mouse_move(
                gpui::point(bounds.right() - px(1.), y),
                None,
                Default::default(),
            );
        }
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(
                    v.source_row(line, cx).style().mouse_cursor,
                    Some(gpui::CursorStyle::IBeam)
                );
            })
        });
    }
    assert_eq!(tab_bounds.size.height, px(30.));
    for control in ["Open Find", "Workspace view switcher"] {
        assert_eq!(
            cx.debug_bounds(control).unwrap().size.height,
            tab_bounds.size.height
        );
    }
    check_view_switcher_insets(cx, &view);
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .file_tabs
            .read(cx)
            .edges
            .iter()
            .all(|edge| !edge.scrolled())
    }));
    cx.simulate_mouse_move(tab_bounds.center(), None, Default::default());
    cx.run_until_parked();
    draw_tab_geometry(cx);
    assert_eq!(cx.debug_bounds("tab-a/same.rs").unwrap(), tab_bounds);
    assert_eq!(
        cx.debug_bounds("close-a/same.rs").unwrap().size,
        size(px(18.), px(18.))
    );
    click(cx, "close-a/same.rs", false);
    assert!(cx.update(|_, cx| view.read(cx).files.tab().is_none()));
    // Both tabs are permanent for the close-to-empty keyboard checks.
    click(cx, "tracked-0", true);
    click(cx, "folder-b", false);
    click(cx, "tracked-1", true);
    click(cx, "tracked-0", false);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        let file = v.files.text().unwrap();
        assert_eq!(file.path, Path::new("a/same.rs"));
        assert_eq!(file.lines[1].text, "fn stable() {}");
        assert!(!v.files.tokens(1).is_empty());
    });
    check_cached_file_tabs(cx, &view);
    check_file_tab_keys(cx, &view);
    cx.simulate_keystrokes("cmd-a cmd-c");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "// a\nfn stable() {}\n"
    );
    cx.simulate_keystrokes("cmd-f");
    cx.run_until_parked();
    let query = cx.update(|_, cx| view.read(cx).ui.find.clone());
    let set_query = |text: &str, cx: &mut VisualTestContext| {
        cx.update(|w, cx| query.update(cx, |input, cx| input.set_value(text.to_owned(), w, cx)));
        cx.run_until_parked();
    };
    set_query("stable", cx);
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 1);
    finish_transition(cx, std::time::Duration::from_millis(150));
    let mut heights = Vec::new();
    for text in ["x", "x\ny", "x\ny\nz", "x\ny\nz\nw"] {
        set_query(text, cx);
        heights.push(cx.debug_bounds("Find query field").unwrap().size.height);
    }
    assert_eq!(heights[0], px(28.));
    assert!(
        heights[1] > heights[0] && heights[2] > heights[1],
        "{heights:?}"
    );
    assert_eq!(heights[2], heights[3]);
    set_query(&"wrapped word ".repeat(32), cx);
    assert_eq!(
        cx.debug_bounds("Find query field").unwrap().size.height,
        heights[2]
    );
    cx.simulate_keystrokes("escape cmd-p");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len()),
        5
    );
    cx.simulate_input("very-long-name");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let attribution = cx.debug_bounds("File attribution").unwrap();
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: attribution.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-90.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).document_scroll().logical_scroll_top().item_ix > 0));
    click(cx, "Open Find", false);
    set_query("line", cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.hit = 51;
            v.step(1, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 100);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.document_scroll().scroll_to(ListOffset {
                item_ix: 80,
                offset_in_item: px(4.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let top = cx.update(|_, cx| view.read(cx).document_scroll().logical_scroll_top());
    click(cx, "Open Find", false);
    for _ in 0..4 {
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
            let v = view.read(cx);
            let offset = v.document_scroll().logical_scroll_top();
            assert_eq!(
                (offset.item_ix, offset.offset_in_item, v.hit),
                (top.item_ix, top.offset_in_item, 52)
            );
        });
    }
    cx.simulate_keystrokes("escape cmd-r");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
    click(cx, "tracked-0", true);
    // Size the actual window so the last tab ends on the strip's right edge.
    let fitting_width = cx.update(|w, cx| {
        let viewer = view.read(cx);
        let strip = &viewer.file_tabs.read(cx).scroll;
        let last = strip.bounds_for_item(viewer.files.tabs.len() - 1).unwrap();
        (w.viewport_size().width + last.right() - strip.bounds().right()).ceil()
    });
    for (width, clipped) in [(fitting_width, false), (fitting_width - px(4.), true)] {
        cx.simulate_resize(size(width, px(700.)));
        cx.simulate_keystrokes("cmd-1");
        cx.run_until_parked();
        let edges = cx.update(|_, cx| {
            view.read(cx)
                .file_tabs
                .read(cx)
                .edges
                .each_ref()
                .map(|e| e.scrolled())
        });
        assert_eq!(edges, [false, clipped], "at width {width:?}");
    }
    let position = cx.update(|_, cx| view.read(cx).file_tabs.read(cx).scroll.bounds().center());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-90.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let strip = view.read(cx).file_tabs.read(cx);
        assert!(strip.scroll.offset().x < px(0.));
        assert_eq!(
            strip.edges.each_ref().map(|edge| edge.scrolled()),
            [true, false]
        );
    });
    cx.simulate_keystrokes("cmd-9");
    cx.run_until_parked();
    for width in [1220., 850.] {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
        let strip = cx.update(|_, cx| view.read(cx).file_tabs.read(cx).scroll.bounds());
        let find = cx.debug_bounds("Open Find").unwrap();
        assert!(strip.right() <= find.left() && find.right() <= px(width));
    }
    // Quick Open added a permanent third tab. Return to the original file.
    cx.simulate_keystrokes("cmd-1");
    cx.run_until_parked();
    click(cx, "code-0-1-source", false);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).blame.as_ref().unwrap().details.author.clone()),
        "Reviewer"
    );
    let target = cx.update(|_, cx| view.read(cx).active_tab_editor_target().unwrap());
    assert_eq!(target.line, 2);
    assert_eq!(target.path, Path::new("a/same.rs"));
    // The pinned worktree now differs from the reviewed contents.
    fs::write(checkout.join("a/same.rs"), "// work in progress\n").unwrap();
    assert_eq!(
        target.destination().unwrap(),
        crate::editor::Destination::ConfirmLocal(
            checkout.join("a/same.rs").canonicalize().unwrap()
        )
    );
    let generation = cx.update(|_, cx| view.read(cx).files.generation);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Branch(RefSide::Target), w, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let i = v
                .review
                .refs
                .iter()
                .position(|r| r.name == "topic")
                .unwrap();
            v.choose_result(i, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.generation, generation);
        assert_eq!(v.files.text().unwrap().lines[1].text, "fn stable() {}");
        assert!(v.blame.is_some());
    });
    for (zoom, theme, background) in [
        (0, "GitHub Dark", ColorChoice::Custom(0x327855)),
        (1, "GitHub Light", ColorChoice::Theme),
        (-1, "GitHub Dark", ColorChoice::Theme),
    ] {
        let before = cx.update(|_, cx| view.read(cx).file_tabs.read(cx).render_count);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.state.interface_colors.background = background;
                v.set_theme(w, cx);
                v.change_zoom(zoom, w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            let strip = v.file_tabs.read(cx);
            assert!(strip.render_count > before);
            let active = strip
                .scroll
                .bounds_for_item(v.files.active.unwrap())
                .unwrap();
            let height = v.state.zoom.px(30.);
            assert!(
                (active.size.height - height).abs() <= px(1.),
                "{active:?} at {height:?}"
            );
        });
        check_view_switcher_insets(cx, &view);
        let pane = cx.debug_bounds("File pane").unwrap();
        let pill = cx.debug_bounds("File attribution").unwrap();
        let blame = cx.debug_bounds("Line blame").unwrap();
        let inset = cx.update(|_, cx| view.read(cx).state.zoom.px(4.));
        assert!((pane.right() - pill.right() - inset).abs() <= px(1.));
        assert!((pane.bottom() - pill.bottom() - inset).abs() <= px(1.));
        assert!(blame.top() > cx.debug_bounds("Open Find").unwrap().bottom());
        assert!(blame.right() < cx.debug_bounds("Source worktree").unwrap().left());
        check_blame_alignment(cx, &view);
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .file_tabs
                .read(cx)
                .edges
                .iter()
                .any(|edge| edge.scrolled())
        }));
    }
    click(cx, "Diff view", false);
    click(cx, "File view", false);
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 3);
    click(cx, "tracked-2", true);
    assert!(cx.update(|_, cx| matches!(
        view.read(cx).files.tab().unwrap().document,
        Some(Document::Binary)
    )));
    assert!(cx.debug_bounds("Open source file").is_some());
    let binary = cx.update(|_, cx| view.read(cx).active_tab_editor_target().unwrap());
    assert_eq!(binary.line, 1);
    assert_eq!(fs::read(binary.resolve().unwrap()).unwrap(), [0, 1, 2]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.close_file_tab(v.files.active.unwrap(), w, cx);
            v.open_snapshot_file(Path::new("a/same.rs"), OpenMode::Permanent, cx);
            v.reload("topic".into(), "main".into(), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        assert_eq!(v.files.text().unwrap().lines[0].text, "fn newer() {}");
        assert!(
            v.files
                .tabs
                .iter()
                .all(|t| t.path != Path::new("b/same.rs"))
        );
    });
    check_note_transfer(cx, &view);
}

fn check_view_switcher_insets(cx: &mut VisualTestContext, view: &gpui::Entity<Viewer>) {
    let group = cx.debug_bounds("Workspace view switcher").unwrap();
    let diff = cx.debug_bounds("Diff view").unwrap();
    let file = cx.debug_bounds("File view").unwrap();
    let zoom = cx.update(|_, cx| {
        let viewer = view.read(cx);
        assert_ne!(viewer.colors.sidebar_border, viewer.colors.panel);
        viewer.state.zoom
    });
    for inset in [
        diff.left() - group.left(),
        group.right() - file.right(),
        diff.top() - group.top(),
        group.bottom() - diff.bottom(),
        file.top() - group.top(),
        group.bottom() - file.bottom(),
    ] {
        assert!((inset - zoom.px(3.)).abs() <= px(1.));
    }
}

fn check_blame_alignment(cx: &mut VisualTestContext, view: &gpui::Entity<Viewer>) {
    let checkout = cx.update(|_, cx| view.read(cx).review.source_worktree.clone());
    for worktree in [None, checkout] {
        let has_worktree = worktree.is_some();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.review.source_worktree = worktree;
                cx.notify();
            })
        });
        cx.run_until_parked();
        let right = cx.debug_bounds("Line blame").unwrap().right();
        let tree = has_worktree.then(|| cx.debug_bounds("Source worktree").unwrap());
        for (line, author) in [
            ("code-0-0-source", "Alexandra Long Reviewer Name"),
            ("code-0-1-source", "Reviewer"),
        ] {
            click(cx, line, false);
            assert_eq!(
                cx.update(|_, cx| view.read(cx).blame.as_ref().unwrap().details.author.clone()),
                author
            );
            assert_eq!(cx.debug_bounds("Line blame").unwrap().right(), right);
            if let Some(tree) = tree {
                assert_eq!(cx.debug_bounds("Source worktree"), Some(tree));
            }
            let content_end = tree.map_or(right, |b| b.right());
            let padding = cx.update(|_, cx| view.read(cx).state.zoom.px(12.));
            let pill = cx.debug_bounds("File attribution").unwrap();
            assert!(
                (pill.right() - content_end - padding).abs() <= px(1.),
                "{author}: {pill:?}, label right {right:?}, worktree {tree:?}, padding {padding:?}"
            );
        }
    }
}

fn check_empty_file_layout(cx: &mut VisualTestContext) {
    let pane = cx.debug_bounds("File pane").unwrap();
    let art = cx.debug_bounds("File state illustration").unwrap();
    let label = cx.debug_bounds("No files open").unwrap();
    assert_eq!(art.size, size(px(130.), px(96.)));
    assert_eq!(label.size.height, px(20.));
    assert_eq!(label.top() - art.bottom(), px(4.));
    assert!((pane.center().x - art.center().x).abs() <= px(1.));
    assert!((art.center().x - label.center().x).abs() <= px(1.));
    let center_y = (art.top() + label.bottom()) / 2.;
    assert!((pane.center().y - center_y).abs() <= px(1.));
}

fn check_cached_file_tabs(cx: &mut VisualTestContext, view: &gpui::Entity<Viewer>) {
    let renders = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).file_tabs.read(cx).render_count)
    };
    let before = renders(cx);
    let start = Pos {
        file: 0,
        side: Side::Source,
        line: 1,
        byte: 3,
    };
    let selection = Some((start, Pos { byte: 9, ..start }));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.selection = selection;
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        renders(cx),
        before,
        "document selection invalidated the strip"
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.search("stable", false, cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 1);
    assert_eq!(renders(cx), before, "search invalidated the strip");

    // Cached frames reuse the hitboxes but don't populate GPUI's debug selectors.
    let second = cx.update(|_, cx| {
        let scroll = &view.read(cx).file_tabs.read(cx).scroll;
        scroll.bounds_for_item(1).unwrap().center() + scroll.offset()
    });
    cx.simulate_mouse_move(second, None, Default::default());
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.active, Some(0));
        assert!(!v.files.tabs[1].focus.is_focused(w));
        assert!(v.selection == selection);
    });
    cx.simulate_click(second, Default::default());
    cx.run_until_parked();
    assert!(renders(cx) > before);
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.active, Some(1));
        assert!(v.files.tabs[1].focus.is_focused(w));
        assert!(v.selection.is_none());
    });
    cx.simulate_keystrokes("ctrl-tab");
    cx.run_until_parked();
    let focused = renders(cx);
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.active, Some(0));
        assert!(v.files.tabs[0].focus.is_focused(w));
        assert!(v.selection == selection);
        w.focus(&v.focus);
    });
    cx.run_until_parked();
    assert!(
        renders(cx) > focused,
        "leaving tab focus must refresh the strip"
    );
}

#[gpui::test]
fn recent_tab_cycle_commits_only_on_control_release(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(4);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    for i in 0..4 {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(
                    Path::new(&format!("file{i:02}.txt")),
                    OpenMode::Permanent,
                    cx,
                );
            })
        });
    }
    cx.run_until_parked();
    let check = |cx: &mut VisualTestContext, keys: &str, expected| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let files = &view.read(cx).files;
            assert_eq!(files.active, Some(expected), "{keys}");
            assert_eq!(
                files.tab().unwrap().path,
                Path::new(&format!("file{expected:02}.txt"))
            );
        });
    };
    check(cx, "ctrl-tab", 0);
    check(cx, "ctrl-shift-tab", 3);
    cx.update(|_, cx| view.update(cx, |v, _| v.state.cycle_recent_tabs = true));
    // The last visits are 3, 0, 2, 1. Holding Ctrl keeps that order stable.
    check(cx, "ctrl-tab", 0);
    check(cx, "ctrl-tab", 2);
    check(cx, "ctrl-shift-tab", 0);
    check(cx, "ctrl-tab ctrl-tab ctrl-tab", 3);
    check(cx, "ctrl-tab ctrl-tab", 2);
    cx.simulate_modifiers_change(Modifiers::default());
    check(cx, "ctrl-tab", 3);
    cx.simulate_modifiers_change(Modifiers::default());
    check(cx, "ctrl-tab", 2);
    cx.simulate_modifiers_change(Modifiers::default());
    check(cx, "cmd-shift-[", 1);
    check(cx, "cmd-1", 0);
    check(cx, "ctrl-shift-tab", 3);
    cx.simulate_modifiers_change(Modifiers::default());
    check(cx, "cmd-w", 2);
    check(cx, "ctrl-tab", 0);
    cx.simulate_modifiers_change(Modifiers::default());
    check(cx, "cmd-shift-t", 3);
    check(cx, "ctrl-tab", 0);
}

#[gpui::test]
fn cycling_past_a_file_does_not_install_its_server(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::Python, install::Status};
    let repo = repository();
    fs::write(repo.path().join("other.py"), "count = 1").unwrap();
    fs::write(repo.path().join("note.txt"), "before").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(repo.path().join("note.txt"), "after").unwrap();
    commit(repo.path(), "change");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let server = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.cycle_recent_tabs = true;
            for name in ["other.py", "note.txt"] {
                v.open_snapshot_file(Path::new(name), OpenMode::Permanent, cx);
            }
            v.language_servers[&Python].clone()
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-tab");
    advance_animation(cx, 500);
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).files.active, Some(0));
        assert!(matches!(server.read(cx).status, Status::Available));
    });
    cx.simulate_keystrokes("ctrl-tab");
    cx.simulate_modifiers_change(Modifiers::default());
    advance_animation(cx, 500);
    assert!(cx.update(|_, cx| matches!(server.read(cx).status, Status::Available)));
    cx.simulate_keystrokes("ctrl-tab");
    cx.simulate_modifiers_change(Modifiers::default());
    advance_animation(cx, 500);
    // The offline installer reports a failure only for the committed tab.
    assert!(cx.update(|_, cx| matches!(server.read(cx).status, Status::Failed(_))));
}

fn check_file_tab_keys(cx: &mut VisualTestContext, view: &gpui::Entity<Viewer>) {
    for (key, active) in [
        ("ctrl-tab", 1),
        ("ctrl-tab", 0),
        ("ctrl-shift-tab", 1),
        ("cmd-shift-]", 0),
        ("cmd-shift-[", 1),
        ("cmd-}", 0),
        ("cmd-{", 1),
        ("cmd-1", 0),
        ("cmd-9", 1),
        ("cmd-2", 1),
        ("cmd-8", 1),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| view.read(cx).files.active),
            Some(active),
            "{key}"
        );
    }
    cx.simulate_keystrokes("cmd-p cmd-w ctrl-tab");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_some());
        assert_eq!((v.files.tabs.len(), v.files.active), (2, Some(1)));
    });
    let viewport = cx.update(|w, _| w.viewport_size());
    // A different pane size distinguishes a fresh layout from retained debug bounds.
    cx.simulate_resize(size(viewport.width, viewport.height + px(40.)));
    cx.simulate_keystrokes("escape cmd-w cmd-w");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.tab().is_none()));
    check_empty_file_layout(cx);
    cx.simulate_resize(viewport);
    click(cx, "tracked-0", false);
    click(cx, "tracked-1", true);
    click(cx, "tracked-0", false);
}

fn check_note_transfer(cx: &mut VisualTestContext, view: &gpui::Entity<Viewer>) {
    click(cx, "Diff view", false);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let file = v
                .review
                .files
                .iter()
                .position(|f| f.name() == "topic.kt")
                .unwrap();
            let start = Pos {
                file,
                side: Side::Source,
                line: 0,
                byte: 0,
            };
            let mut note = Note::from_range(&v.review, start, Pos { byte: 3, ..start }).unwrap();
            note.comment = "Check whether this value should follow the current review.".repeat(5);
            let mut resolved = note.clone();
            resolved.resolved = true;
            v.state.notes = vec![note, resolved];
            v.anchors();
            v.rebuild();
            v.open_panel(Page::Notes, w, cx);
            v.resolved_slide.set(true);
        })
    });
    finish_transition(cx, crate::motion::PANEL_DURATION);
    for (width, docked) in [(1440., true), (850., false)] {
        cx.simulate_resize(size(px(width), px(850.)));
        cx.run_until_parked();
        let panel = if docked {
            "Docked panel"
        } else {
            "Overlay panel"
        };
        let width = cx.debug_bounds(panel).unwrap().size.width - px(32.);
        for id in ["review-note-0", "review-note-1"] {
            assert_eq!(cx.debug_bounds(id).unwrap().size.width, width);
        }
        for _ in 0..2 {
            cx.update(|_, cx| view.update(cx, |v, cx| v.resolve_note(0, cx)));
            for _ in 0..3 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(6));
                cx.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear();
                });
                let sizes = cx.update(|_, cx| view.read(cx).note_sizes.clone());
                let fraction = |r: bool, b: Option<gpui::Bounds<gpui::Pixels>>| {
                    b.map_or(0., |bounds| {
                        assert_eq!(
                            bounds.size.width, width,
                            "resolved={r}, bounds={bounds:?}, sizes={sizes:?}"
                        );
                        f32::from(bounds.size.height) / f32::from(sizes[&(0, r)].height)
                    })
                };
                let total = fraction(false, cx.debug_bounds("open-slot-0"))
                    + fraction(true, cx.debug_bounds("resolved-slot-0"));
                assert!(
                    (total - 1.).abs() < 0.025,
                    "Transfer occupied {total} cards"
                );
            }
        }
        advance_animation(cx, crate::motion::NOTE_TRANSFER_DURATION.as_millis() as u64);
        assert_eq!(cx.debug_bounds("review-note-0").unwrap().size.width, width);
    }
}

#[test]
fn source_tree_reads_links_and_submodules_without_following_them() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    std::os::unix::fs::symlink("missing\nname", root.join("link\there")).unwrap();
    commit(root, "Add link");
    let oid = git2::Repository::open(root)
        .unwrap()
        .head()
        .unwrap()
        .target()
        .unwrap();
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
    let entries = crate::snapshot::entries(root, "HEAD").unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].path, Path::new("link\there"));
    let Document::Text(link, _) = entries[0].load(root).unwrap() else {
        panic!("expected symlink text")
    };
    assert_eq!(link.lines[0].text, "missing");
    assert_eq!(link.lines[1].text, "name");
    assert!(
        matches!(entries[1].load(root).unwrap(),Document::Message(msg) if msg == format!("Submodule at {oid}"))
    );
}

#[gpui::test]
fn slow_command_click_shows_only_the_current_lookup_in_both_views(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{
        LanguageAdapter::TypeScript,
        install::Status,
        tests::{mock_server, wait_for},
    };
    use std::time::{Duration, Instant};
    let repo = repository();
    fs::write(repo.path().join("pending.ts"), "first second\n").unwrap();
    fs::write(repo.path().join("main.ts"), "const a = 1;").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(repo.path().join("indexing.ts"), "first second\n").unwrap();
    commit(repo.path(), "topic");
    let (data, view, cx) = open_view(&repo, cx);
    let log = data.path().join("mock-server.log");
    let tools = mock_server(data.path());
    cx.update(|_, cx| {
        view.read(cx).language_servers[&TypeScript]
            .clone()
            .update(cx, |s, cx| {
                s.status = Status::Ready(tools);
                cx.notify();
            });
        view.update(cx, |v, cx| {
            v.review.source_worktree = None;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let command = Modifiers {
        platform: true,
        ..Default::default()
    };
    let at = |cx: &mut VisualTestContext, x| {
        let line = cx.debug_bounds("code-0-0-source").unwrap();
        gpui::point(line.left() + px(x), line.center().y)
    };
    let message =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).definition_message(cx));
    let ids = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).toasts.ids());
    let check_toast = |cx: &mut VisualTestContext| {
        let active = ids(cx);
        assert_eq!(active.len(), 1);
        advance_animation(cx, 300);
        assert_eq!(ids(cx), active);
        let toast = cx.debug_bounds("Definition progress toast").unwrap();
        let (height, inset) =
            cx.update(|w, cx| (w.viewport_size().height, view.read(cx).state.zoom.px(16.)));
        assert!((toast.left() - inset).abs() <= px(1.));
        assert!((height - toast.bottom() - inset).abs() <= px(1.));
        assert!(toast.contains(&cx.debug_bounds("Spinner").unwrap().center()));
    };
    // The dispatcher and protocol reader run on real threads. Wait for them
    // without advancing the simulated click timer beyond its boundary.
    let expect_progress = |cx: &mut VisualTestContext, expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(4);
        while message(cx).as_deref() != Some(expected) {
            assert!(
                Instant::now() < deadline,
                "Expected {expected}, got {:?}",
                message(cx)
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let first = at(cx, 3.);
    cx.simulate_mouse_move(first, None, command);
    cx.run_until_parked();
    wait_for(&log, "progress sent");
    wait_for(&log, "textDocument/definition");
    advance_animation(cx, 200);
    assert_eq!(message(cx), None);
    assert!(ids(cx).is_empty());
    cx.simulate_click(first, command);
    advance_animation(cx, 149);
    assert_eq!(message(cx), None);
    assert!(ids(cx).is_empty());
    advance_animation(cx, 1);
    expect_progress(cx, "Indexing (42%)");
    check_toast(cx);
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/definition")
            .count(),
        1
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(message(cx), None);
    assert!(ids(cx).is_empty());
    wait_for(&log, "$/cancelRequest");

    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    // Single click opens a preview. No clock advance is needed for didOpen.
    click(cx, "tracked-2", false);
    wait_for(&log, "opened pending.ts");
    assert_eq!(message(cx), None);
    let first = at(cx, 3.);
    cx.simulate_click(first, command);
    cx.run_until_parked();
    advance_animation(cx, 150);
    expect_progress(cx, "Finding definition…");
    check_toast(cx);
    // Progress outlives ordinary timed notices. Closing it leaves the lookup running.
    advance_animation(cx, 8500);
    assert_eq!(ids(cx), [2]);
    click(cx, "Dismiss toast 2", false);
    advance_animation(cx, 350);
    advance_animation(cx, 100);
    assert!(ids(cx).is_empty());
    assert_eq!(message(cx).as_deref(), Some("Finding definition…"));
    let second = at(cx, 50.);
    cx.simulate_click(second, command);
    cx.run_until_parked();
    assert_eq!(message(cx), None);
    advance_animation(cx, 150);
    expect_progress(cx, "Finding definition…");
    check_toast(cx);
    click(cx, "tracked-1", true);
    wait_for(&log, "opened main.ts");
    assert_eq!(message(cx), None);
    assert!(ids(cx).is_empty());
    advance_animation(cx, 200);
    assert_eq!(message(cx), None);
}

#[gpui::test]
fn same_file_definition_paints_the_revealed_symbol_on_the_first_frame(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::{Definition, Position};
    let repo = repository();
    let root = repo.path();
    let mut lines: Vec<_> = (0..220).map(|i| format!("value_{i}();")).collect();
    let prefix = format!("/* 🦀 {}*/ const ", "wrapped ".repeat(54));
    for i in [50, 65, 160] {
        lines[i] = format!("{prefix}answer = {i};");
    }
    fs::write(root.join("a.txt"), "before").unwrap();
    fs::write(
        root.join("local.ts"),
        format!("removed();\n{}", lines.join("\n")),
    )
    .unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    lines[0] = "answer();".into();
    for line in &mut lines[160..190] {
        line.push_str("  ");
    }
    fs::write(root.join("local.ts"), lines.join("\n")).unwrap();
    fs::write(root.join("a.txt"), "after").unwrap();
    commit(root, "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1030.), px(540.)));
    let source_id = |v: &Viewer, number: usize| {
        v.review.files[1]
            .lines
            .iter()
            .position(|l| l.new == Some(number + 1))
            .unwrap()
    };
    let visible = |v: &Viewer, number| {
        let id = source_id(v, number);
        v.rows.iter().any(|row| row.contains_line(1, id))
    };
    let jump = |cx: &mut VisualTestContext, line, split| {
        // Jump back from the first revealed section as well as down from the header.
        let upward = line == 50;
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.switch_layout(split, cx);
                let start = upward.then(|| source_id(v, 153));
                v.jump(1, start, cx);
            })
        });
        cx.run_until_parked();
        let origin = if upward {
            "code-1-161-source"
        } else {
            "code-1-3-source"
        };
        let bounds = cx.debug_bounds(origin).unwrap();
        let at = gpui::point(bounds.left() + px(3.), bounds.center().y);
        assert!(cx.debug_bounds("Diff pane").unwrap().contains(&at));
        if let Some(sticky) = cx.debug_bounds("sticky-1") {
            assert!(
                !sticky.contains(&at),
                "{origin} is covered by the file header"
            );
        }
        cx.simulate_mouse_move(at, None, Default::default());
        let utf16 = prefix.encode_utf16().count();
        let target = Definition {
            path: "local.ts".into(),
            range: Position { line, utf16 }..Position {
                line,
                utf16: utf16 + 6,
            },
        };
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.scroll_frames = Some(vec![]);
                v.open_definition(target, w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| w.draw(cx).clear());
        let pane = cx.debug_bounds("Diff pane").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                assert!(
                    !v.files.enabled && v.files.tabs.is_empty(),
                    "origin {origin}, destination {line}, split {split}"
                );
                assert_eq!(v.selected_code().as_deref(), Some("answer"));
                let (pos, _) = v.selection.unwrap();
                assert_eq!(
                    (pos.file, pos.line, pos.side),
                    (1, source_id(v, line), Side::Source)
                );
                let top = v.scroll.logical_scroll_top();
                let frames = v.scroll_frames.take().unwrap();
                assert!(!frames.is_empty());
                for frame in frames {
                    assert_eq!(
                        frame.item_ix, top.item_ix,
                        "intermediate frame {frame:?}, final {top:?}"
                    );
                    assert!((frame.offset_in_item - top.offset_in_item).abs() <= px(1.));
                }
                let row = v
                    .rows
                    .iter()
                    .position(|r| r.contains_line(1, pos.line))
                    .unwrap();
                let bounds = v.scroll.bounds_for_item(row).unwrap();
                assert!(bounds.top() < pane.center().y && bounds.bottom() > pane.center().y);
            })
        });
    };
    jump(cx, 160, true);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.projection(1).is_some());
        for n in 4..220 {
            assert_eq!(visible(v, n), (150..=170).contains(&n), "line {n}");
        }
    });
    jump(cx, 50, false);
    jump(cx, 65, true);
    jump(cx, 50, true);
    let check = |v: &Viewer| {
        for n in 4..220 {
            assert_eq!(
                visible(v, n),
                (40..=75).contains(&n) || (150..=170).contains(&n),
                "line {n}"
            );
        }
    };
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            check(v);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            check(v);
            v.expand_gap(1, 1, git::RevealFrom::Above, cx);
            assert!(visible(v, 95) && !visible(v, 96));
            v.expand_gap(1, 1, git::RevealFrom::Below, cx);
            assert!(visible(v, 130) && !visible(v, 129));
            v.reveal_all_lines(1, cx);
            assert!(!v.has_hidden_lines(1));
            v.toggle_whitespace(cx);
        })
    });
    jump(cx, 50, false);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.projection(1).is_none());
        assert!(visible(v, 40) && visible(v, 60));
        assert!(!visible(v, 39) && !visible(v, 61));
    });
}

#[gpui::test]
fn definition_follows_the_source_when_whitespace_alignment_reuses_a_patch_line(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::{Definition, Position};
    use crate::viewer::Row;

    let repo = repository();
    let root = repo.path();
    let path = root.join("local.ts");
    let body = "  const answer = 1;\n  answer;\n}\n";
    fs::write(&path, format!("function a() {{\n{body}")).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    // Git matches the original body to b, while the whitespace filter aligns it with a.
    let first = "function a() {\n    const answer = 1;\n    answer;\n  }\n";
    fs::write(&path, format!("{first}function b() {{\n{body}")).unwrap();
    commit(root, "reindent a and add b");
    let (_data, view, cx) = open_view(&repo, cx);
    for split in [true, false] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        let bounds = cx.debug_bounds("code-0-7-source").unwrap();
        let at = gpui::point(bounds.left() + px(20.), bounds.center().y);
        cx.simulate_mouse_move(at, None, Default::default());
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let target = Definition {
                    path: "local.ts".into(),
                    range: Position { line: 5, utf16: 8 }..Position { line: 5, utf16: 14 },
                };
                v.open_definition(target, w, cx);
                let line = v.selection.unwrap().0.line;
                assert_eq!(v.review.files[0].lines[line].new, Some(6));
                let row = v.center_match.as_ref().unwrap().row;
                assert!(
                    v.rows[..row]
                        .iter()
                        .any(|r| matches!(r, Row::Code(0, Some(id), _) if *id == line))
                );
                assert!(matches!(v.rows[row], Row::Code(0, _, Some(id)) if id == line));
            })
        });
    }
}

#[gpui::test]
fn definition_choice_respects_the_file_view_setting(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::TypeScript, install::Status, tests::mock_server};
    use std::time::{Duration, Instant};
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("target.ts"), "const answer = 1;").unwrap();
    fs::write(root.join("other.ts"), "const answer = 2;\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("other.ts"), "const answer = 2;\nanswer;\n").unwrap();
    commit(root, "call site");
    let (data, view, cx) = open_view(&repo, cx);
    let tools = mock_server(data.path());
    cx.update(|_, cx| {
        view.read(cx).language_servers[&TypeScript]
            .clone()
            .update(cx, |s, cx| {
                s.status = Status::Ready(tools);
                cx.notify();
            });
    });
    cx.run_until_parked();
    for (always, context_menu) in [(false, false), (false, true), (true, false)] {
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                v.state.always_open_definitions_in_file_view = always
            })
        });
        let bounds = cx.debug_bounds("code-0-2-source").unwrap();
        let at = gpui::point(bounds.left() + px(3.), bounds.center().y);
        if !context_menu {
            cx.simulate_click(
                at,
                Modifiers {
                    platform: true,
                    ..Default::default()
                },
            );
        } else {
            cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
            cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
            cx.run_until_parked();
            click(cx, "Context Go to Definition", false);
        }
        // The mock server returns target.ts and then the same file, other.ts.
        let until = Instant::now() + Duration::from_secs(5);
        while cx.debug_bounds("Definition choices").is_none() {
            assert!(Instant::now() < until, "missing definition picker");
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        advance_animation(cx, 150);
        click(cx, "definition-choice-1", false);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.files.enabled, always);
            assert_eq!(v.files.tabs.len(), usize::from(always));
            assert_eq!(v.selected_code().as_deref(), Some("answer"));
            assert_eq!(v.selection.unwrap().0.line, usize::from(!always));
            assert!(v.definition_choices().is_none());
        });
    }
}

#[gpui::test]
fn command_click_opens_reviewed_source_tabs_from_either_side(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter, install::Status};
    use std::time::{Duration, Instant};
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run(root, &["init", "-qb", "main"]);
    run(root, &["config", "user.name", "Reviewer"]);
    run(root, &["config", "user.email", "review@example.invalid"]);
    run(root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("target.ts"), "const answer = 42;").unwrap();
    let mut far = vec![String::from("const value = 1;"); 180];
    far[110] = format!("{}answer", "wrapped ".repeat(50));
    fs::write(root.join("far.ts"), far.join("\n")).unwrap();
    fs::write(root.join("other.ts"), "const answer = 43;").unwrap();
    fs::write(root.join("main.ts"), "answer;\nconst other = 1;\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("main.ts"), "answer;\nconst other = 2;\n").unwrap();
    commit(root, "source");
    fs::write(root.join("target.ts"), "local edit").unwrap();

    let data = tempfile::tempdir().unwrap();
    let tools = crate::lsp::tests::mock_server(data.path());
    let log = data.path().join("mock-server.log");
    State::for_repo(root).save(data.path()).unwrap();
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let v = cx.new(|cx| Viewer::new(data.path().into(), w, cx));
        v.read(cx).language_servers[&LanguageAdapter::TypeScript]
            .clone()
            .update(cx, |s, _| s.status = Status::Ready(tools));
        view = Some(v.clone());
        gpui_component::Root::new(v, w, cx)
    });
    let view = view.unwrap();
    cx.simulate_resize(size(px(1220.), px(700.)));
    cx.run_until_parked();
    // The first visible source warms without advancing the GPUI clock.
    crate::lsp::tests::wait_for(&log, "textDocument/didOpen");
    let command = Modifiers {
        platform: true,
        ..Default::default()
    };
    let point = |cx: &mut VisualTestContext, id| {
        let b = cx.debug_bounds(id).unwrap();
        gpui::point(b.left() + px(3.), b.center().y)
    };
    let base = point(cx, "code-0-1-base");
    let right_click = |cx: &mut VisualTestContext, point| {
        cx.simulate_mouse_down(point, gpui::MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(point, gpui::MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
    };
    right_click(cx, base);
    assert!(cx.debug_bounds("Context Go to Definition").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let source = point(cx, "code-0-1-source");
    right_click(cx, source);
    assert!(cx.debug_bounds("Context Go to Definition").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_mouse_move(source, None, command);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if cx.update(|_, cx| view.read(cx).definition_underline(0, 1, Side::Source)) == Some(0..6) {
            break;
        }
        assert!(Instant::now() < until, "No definition preview");
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.executor().advance_clock(Duration::from_millis(40));
    cx.simulate_mouse_move(source + gpui::point(px(9.), px(0.)), None, command);
    cx.executor().advance_clock(Duration::from_millis(34));
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).has_prefetched_definition()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.has_prefetched_definition());
        assert!(!v.definition_pending() && v.toasts.definition().is_none());
        assert!(!v.files.enabled && v.files.tabs.is_empty());
        assert!(!v.files.listing && !v.files.entries().is_empty());
        assert!(v.selection.is_none());
    });
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| view.update(cx, |v, _| v.highlight_gate = Some(gate)));
    cx.simulate_click(source, command);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.tabs[0].document.as_ref().unwrap().needs_highlight());
        assert_eq!(v.files.text().unwrap().lines[0].text, "const answer = 42;");
        let (start, end) = v.selection.unwrap();
        assert_eq!((start.line, start.byte, end.byte), (0, 6, 12));
    });
    release.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    assert!(cx.debug_bounds("File pane").is_some());
    advance_animation(cx, WORKSPACE_MS);
    assert!(!cx.update(|_, cx| view.read(cx).workspace.has_outgoing()));
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled);
        assert_eq!(v.files.tabs.len(), 1);
        assert!(!v.files.tabs[0].document.as_ref().unwrap().needs_highlight());
        assert_eq!(v.files.text().unwrap().lines[0].text, "const answer = 42;");
        let (start, end) = v.selection.unwrap();
        assert_eq!((start.line, start.byte, end.byte), (0, 6, 12));
    });
    assert_eq!(
        fs::read_to_string(&log)
            .unwrap()
            .matches("textDocument/definition")
            .count(),
        1
    );

    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(false, w, cx);
            v.switch_layout(false, cx);
        })
    });
    cx.run_until_parked();
    let deleted = point(cx, "code-0-2-base");
    cx.simulate_mouse_move(deleted, None, command);
    let until = Instant::now() + Duration::from_secs(5);
    while cx.update(|_, cx| view.read(cx).definition_underline(0, 2, Side::Base)) != Some(0..5) {
        assert!(Instant::now() < until, "No target definition preview");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    cx.simulate_click(deleted, command);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if cx.debug_bounds("Definition choices").is_some() {
            break;
        }
        assert!(Instant::now() < until, "No definition picker");
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.update(|_, cx| {
        assert!(!view.read(cx).has_prefetched_definition());
        let choices = view.read(cx).definition_choices().unwrap();
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].path, Path::new("target.ts"));
        assert_eq!(choices[1].path, Path::new("other.ts"));
    });
    advance_animation(cx, 150);
    let picker = cx.debug_bounds("Definition choices").unwrap();
    let choice = cx.debug_bounds("definition-choice-0").unwrap();
    assert_eq!(picker.right() - choice.right(), px(8.));
    click(cx, "definition-choice-0", false);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled);
        assert_eq!(v.files.tabs.len(), 1);
        assert_eq!(v.files.tab().unwrap().path, Path::new("target.ts"));
        assert!(v.definition_choices().is_none());
    });
    assert_eq!(
        fs::read_to_string(log)
            .unwrap()
            .matches("textDocument/definition")
            .count(),
        2
    );

    // A context action must use the pointer over this file, even with a selection.
    let at = point(cx, "code-0-0-source");
    right_click(cx, at);
    click(cx, "Context Go to Definition", false);
    let until = Instant::now() + Duration::from_secs(4);
    while !cx.update(|_, cx| view.read(cx).toasts.definition().is_some()) {
        assert!(Instant::now() < until, "missing no-definition feedback");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.review.source_worktree = Some(root.into());
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Definition notice").is_some());
    // A real retry used to delete the visible warning before resolving the token.
    advance_animation(cx, 1500);
    let initial = cx.debug_bounds("Definition notice").unwrap();
    let ids = cx.update(|_, cx| view.read(cx).toasts.ids());
    let flash =
        |cx: &mut VisualTestContext| toast_flashes(&view, cx).first().map(|&(_, value)| value);
    assert_eq!(flash(cx), None);
    cx.simulate_click(at, command);
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        cx.run_until_parked();
        if flash(cx).is_some() {
            break;
        }
        assert!(Instant::now() < until, "no flash on repeated command-click");
        std::thread::sleep(Duration::from_millis(5));
    }
    advance_animation(cx, 54);
    assert!((flash(cx).unwrap() - 1.).abs() < 0.001);
    assert_eq!(cx.debug_bounds("Definition notice").unwrap(), initial);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), ids);
    advance_animation(cx, 246);
    assert_eq!(flash(cx), None);
    advance_animation(cx, 2699);
    assert!(cx.update(|_, cx| view.read(cx).toasts.definition().is_some()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).toasts.definition().is_none()));
    assert!(cx.debug_bounds("File attribution").is_some());

    use crate::lsp::{Definition, Position};
    let jump = |path: &str| Definition {
        path: path.into(),
        range: Position {
            line: 110,
            utf16: 400,
        }..Position {
            line: 110,
            utf16: 406,
        },
    };
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(false, w, cx);
            v.open_definition(jump("missing.ts"), w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.files.enabled && v.toasts.definition().is_some());
            v.open_definition(jump("far.ts"), w, cx);
            assert!(v.definition_pending() && !v.files.enabled);
            v.jump(0, None, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && !v.definition_pending());
        assert_eq!(v.files.tabs.len(), 1);
    });
    for width in [1000., 850.] {
        cx.simulate_resize(size(px(width), px(630.)));
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(1, w, cx);
                v.file_frames = Some(vec![]);
                v.open_definition(jump("far.ts"), w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| w.draw(cx).clear());
        advance_animation(cx, WORKSPACE_MS);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert!(v.files.enabled);
                assert_eq!(v.files.tabs.len(), 2);
                assert_eq!(v.files.tab().unwrap().path, Path::new("far.ts"));
                assert_eq!(v.selected_code().as_deref(), Some("answer"));
                let offset = v.document_scroll().logical_scroll_top();
                assert!(offset.item_ix > 90 && offset.item_ix <= 110, "{offset:?}");
                let frames = v.file_frames.take().unwrap();
                assert!(!frames.is_empty());
                for frame in &frames {
                    let (id, frame) = frame.expect("showed a loading frame before the destination");
                    assert_eq!(id, v.files.tab().unwrap().id);
                    assert!(
                        frame.item_ix == offset.item_ix
                            && (frame.offset_in_item - offset.offset_in_item).abs() < px(1.),
                        "unexpected jump {frames:?} to {offset:?}"
                    );
                }
                v.switch_view(false, w, cx);
            })
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn deprecations_follow_visible_revisions_tabs_and_server_availability(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::{LanguageAdapter, install::Status};
    use std::time::{Duration, Instant};
    let repo = repository();
    let path = repo.path().join("main.ts");
    fs::write(&path, "/** Current */\nconst legacy = 1;\nuse(legacy);").unwrap();
    fs::write(repo.path().join("slow.ts"), "const x = 0;").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(&path, "/** @deprecated */\nconst legacy = 1;\nuse(legacy);").unwrap();
    commit(repo.path(), "deprecated in source");
    fs::write(&path, "unrelated local edits").unwrap();
    let (data, view, cx) = open_view(&repo, cx);
    let server =
        cx.update(|_, cx| view.read(cx).language_servers[&LanguageAdapter::TypeScript].clone());
    let counts = |cx: &mut VisualTestContext, side: Side| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            let marks = |n| {
                let line = v
                    .code_file(0)
                    .unwrap()
                    .lines
                    .iter()
                    .find(|l| side.number(l) == Some(n))
                    .unwrap();
                v.deprecated_on_line(v.mode(), 0, side, line)
                    .into_iter()
                    .flatten()
                    .map(|mark| line.text[mark.bytes.clone()].to_string())
                    .collect::<Vec<_>>()
            };
            (marks(2), marks(3))
        })
    };
    let log = data.path().join("mock-server.log");
    let requests = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .matches("textDocument/diagnostic")
            .count()
    };
    let wait = |cx: &mut VisualTestContext, ready: &dyn Fn(&mut VisualTestContext) -> bool| {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if ready(cx) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "server log: {:?}",
                fs::read_to_string(&log)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // A failed initial install still allows local JSDoc declaration styling.
    advance_animation(cx, 350);
    assert!(cx.update(|_, cx| matches!(server.read(cx).status, Status::Failed(_))));
    assert_eq!(
        counts(cx, Side::Source),
        (vec!["legacy".to_string()], vec![])
    );
    assert_eq!(counts(cx, Side::Base), (vec![], vec![]));
    cx.update(|_, cx| {
        server.update(cx, |s, cx| {
            s.status = Status::Ready(crate::lsp::tests::mock_server(data.path()));
            cx.notify();
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 299);
    assert_eq!(requests(), 0);
    advance_animation(cx, 1);
    wait(cx, &|cx| {
        requests() == 2 && !counts(cx, Side::Source).1.is_empty()
    });
    let both = (vec!["legacy".to_string()], vec!["legacy".to_string()]);
    for split in [false, true] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        assert_eq!(counts(cx, Side::Source), both);
        assert_eq!(counts(cx, Side::Base), (vec![], vec![]));
    }
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    let open = |cx: &mut VisualTestContext, name: &str| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(Path::new(name), OpenMode::Preview, cx)
            })
        });
        cx.run_until_parked();
    };
    open(cx, "main.ts");
    advance_animation(cx, 400);
    assert_eq!(counts(cx, Side::Source), both);
    assert_eq!(requests(), 2, "same revision reused across views");
    open(cx, "slow.ts");
    advance_animation(cx, 100);
    open(cx, "main.ts");
    advance_animation(cx, 400);
    assert_eq!(requests(), 2, "short stays never issue diagnostics");
    open(cx, "slow.ts");
    advance_animation(cx, 350);
    wait(cx, &|_| requests() == 3);
    open(cx, "main.ts");
    wait(cx, &|_| {
        fs::read_to_string(&log)
            .unwrap()
            .contains("$/cancelRequest")
    });
    assert_eq!(counts(cx, Side::Source), both);
    cx.update(|_, cx| server.update(cx, |s, cx| s.remove(cx)));
    cx.run_until_parked();
    assert_eq!(
        counts(cx, Side::Source),
        (vec!["legacy".to_string()], vec![])
    );
}

#[gpui::test]
fn visible_source_falls_back_and_debounces_scroll_changes(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{
        LanguageAdapter,
        install::Status,
        tests::{mock_server, wait_for},
    };
    use std::time::Duration;
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.txt"), "before").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("a.txt"), "after").unwrap();
    for name in ["b.ts", "c.ts", "d.ts"] {
        fs::write(root.join(name), "const x = 1;\n".repeat(120)).unwrap();
    }
    commit(root, "topic");
    let (data, view, cx) = open_view(&repo, cx);
    let log = data.path().join("mock-server.log");
    let tools = mock_server(data.path());
    cx.update(|_, cx| {
        view.read(cx).language_servers[&LanguageAdapter::TypeScript]
            .clone()
            .update(cx, |s, cx| {
                s.status = Status::Ready(tools);
                cx.notify();
            });
        view.update(cx, |v, cx| v.jump(0, None, cx));
    });
    cx.run_until_parked();
    let advance = |cx: &mut VisualTestContext, millis| {
        cx.executor().advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
    };
    advance(cx, 150);
    wait_for(&log, "opened b.ts");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.jump(1, None, cx);
            v.toggle_file(1);
        })
    });
    cx.run_until_parked();
    advance(cx, 100);
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(3, None, cx)));
    cx.run_until_parked();
    advance(cx, 149);
    assert_eq!(
        fs::read_to_string(&log).unwrap().matches("opened ").count(),
        1
    );
    advance(cx, 1);
    wait_for(&log, "opened d.ts");
    let records = fs::read_to_string(&log).unwrap();
    assert!(!records.contains("opened c.ts"));
    assert_eq!(records.matches("initialize\n").count(), 1);

    // Open the same file while its diff warm-up is still waiting. The
    // installed server should receive didOpen without another clock advance.
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(2, None, cx)));
    cx.run_until_parked();
    advance(cx, 60);
    let destination = crate::viewer::FileDestination {
        path: "c.ts".into(),
        line: None,
    };
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_in_file_view(destination, w, cx)));
    cx.run_until_parked();
    wait_for(&log, "opened c.ts");
}

#[gpui::test]
fn large_source_loads_the_page_at_the_scrolled_position(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let path = Path::new("large.ts");
    fs::write(repo.path().join(path), "old\n").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(repo.path().join(path), "const answer = 42;\n".repeat(5000)).unwrap();
    commit(repo.path(), "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(path, OpenMode::Permanent, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.syntax.file_tokens(&v.files, 0).is_empty());
            assert!(v.syntax.file_tokens(&v.files, 4200).is_empty());
            v.files.tab().unwrap().scroll.scroll_to(ListOffset {
                item_ix: 4200,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.syntax.file_tokens(&v.files, 4200).is_empty());
    });
}

#[gpui::test]
fn symbol_clicks_are_debounced_and_scoped_to_the_clicked_side(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::TypeScript, install::Status, tests::mock_server};
    use std::time::{Duration, Instant};
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("main.ts"), "answer;\nanswer;\nshadow;\nslow;\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(
        root.join("main.ts"),
        "answer;\nanswer;\nshadow;\nslow;\nother;\n",
    )
    .unwrap();
    commit(root, "source");
    let (data, view, cx) = open_view(&repo, cx);
    let tools = mock_server(data.path());
    let calls = || {
        fs::read_to_string(data.path().join("mock-server.log"))
            .unwrap_or_default()
            .matches("textDocument/references")
            .count()
    };
    cx.update(|_, cx| {
        view.read(cx).language_servers[&TypeScript]
            .clone()
            .update(cx, |s, cx| {
                s.status = Status::Ready(tools);
                cx.notify();
            });
    });
    cx.run_until_parked();
    let hit = |cx: &mut VisualTestContext, id| {
        let b = cx.debug_bounds(id).unwrap();
        cx.simulate_click(
            gpui::point(b.left() + px(4.), b.center().y),
            Modifiers::default(),
        );
        cx.run_until_parked();
    };
    let marks = |cx: &mut VisualTestContext, side, line| {
        cx.update(|_, cx| {
            view.read(cx)
                .occurrences_on_line(
                    Pos {
                        file: 0,
                        line,
                        byte: 0,
                        side,
                    },
                    Some(side),
                )
                .iter()
                .map(|m| m.bytes.clone())
                .collect::<Vec<_>>()
        })
    };
    let wait_for_marks = |cx: &mut VisualTestContext, side, line| {
        let until = Instant::now() + Duration::from_secs(5);
        while marks(cx, side, line).is_empty() {
            assert!(
                Instant::now() < until,
                "missing marks, {} requests",
                calls()
            );
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
    };
    hit(cx, "code-0-1-source");
    advance_animation(cx, 40);
    hit(cx, "code-0-1-base");
    advance_animation(cx, 74);
    assert_eq!(calls(), 0);
    advance_animation(cx, 1);
    wait_for_marks(cx, Side::Base, 1);
    assert_eq!(marks(cx, Side::Base, 2), std::slice::from_ref(&(0..6)));
    assert!(marks(cx, Side::Source, 1).is_empty());
    assert!(marks(cx, Side::Base, 3).is_empty());
    assert_eq!(calls(), 1);
    hit(cx, "code-0-1-base");
    advance_animation(cx, 100);
    assert_eq!(calls(), 1);
    let base = cx.debug_bounds("code-0-1-base").unwrap();
    super::interactions::click_count(cx, gpui::point(base.left() + px(4.), base.center().y), 2);
    advance_animation(cx, 100);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).selected_code()).as_deref(),
        Some("answer")
    );
    assert_eq!(marks(cx, Side::Base, 2).len(), 1);
    assert_eq!(calls(), 1, "selecting the same symbol reuses its lookup");
    hit(cx, "code-0-4-source");
    assert!(marks(cx, Side::Base, 1).is_empty());
    advance_animation(cx, 100);
    let until = Instant::now() + Duration::from_secs(5);
    while calls() < 2 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    hit(cx, "code-0-1-source");
    advance_animation(cx, 100);
    wait_for_marks(cx, Side::Source, 1);
    assert!(marks(cx, Side::Base, 1).is_empty());
    assert_eq!(calls(), 3);
    cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(false, cx)));
    cx.run_until_parked();
    assert_eq!(marks(cx, Side::Source, 2).len(), 1);
    assert_eq!(calls(), 3);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("main.ts"), OpenMode::Permanent, cx);
        })
    });
    advance_animation(cx, WORKSPACE_MS);
    assert!(marks(cx, Side::Source, 1).is_empty());
    let first = cx.debug_bounds("code-0-0-source").unwrap();
    let start = gpui::point(first.left() + px(1.), first.center().y);
    super::interactions::click_count(cx, start, 2);
    advance_animation(cx, 100);
    wait_for_marks(cx, Side::Source, 1);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).selected_code()).as_deref(),
        Some("answer")
    );
    let end = start + gpui::point(px(22.), px(0.));
    for (from, to) in [(start, end), (end, start)] {
        hit(cx, "code-0-2-source");
        assert!(marks(cx, Side::Source, 1).is_empty());
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
        cx.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
        cx.run_until_parked();
        advance_animation(cx, 100);
        wait_for_marks(cx, Side::Source, 1);
        let selection = cx.update(|_, cx| view.read(cx).selected_code()).unwrap();
        assert!("answer".starts_with(&selection) && selection.len() < "answer".len());
    }
    let second = cx.debug_bounds("code-0-1-source").unwrap();
    let before = calls();
    cx.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(second.center(), gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_up(second.center(), gpui::MouseButton::Left, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 100);
    assert!(marks(cx, Side::Source, 1).is_empty());
    assert_eq!(calls(), before);
}

#[gpui::test]
fn target_definitions_use_original_lines_and_only_open_surviving_source_locations(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::{Definition, Position};
    let repo = repository();
    let root = repo.path();
    let body = (0..80)
        .map(|i| format!("value_{i}();\n"))
        .collect::<String>();
    let old = format!("answer();\n{body}const answer = 1;\n{body}");
    fs::write(root.join("a.ts"), &old).unwrap();
    fs::write(root.join("gone.ts"), "const answer = 2;").unwrap();
    fs::write(root.join("changed.ts"), "const answer = 3;").unwrap();
    fs::write(root.join("old.ts"), format!("const answer = 4;\n{body}")).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(
        root.join("a.ts"),
        old.replacen("answer();", "new_call();", 1),
    )
    .unwrap();
    fs::remove_file(root.join("gone.ts")).unwrap();
    fs::write(root.join("changed.ts"), "const other = 3;").unwrap();
    fs::remove_file(root.join("old.ts")).unwrap();
    fs::write(
        root.join("renamed.ts"),
        format!("// added\nconst answer = 4;\n{body}"),
    )
    .unwrap();
    commit(root, "source");
    let (_data, view, cx) = open_view(&repo, cx);
    let jump = |cx: &mut VisualTestContext, path: &str, line| {
        let b = cx.debug_bounds("code-0-1-base").unwrap();
        cx.simulate_mouse_move(
            gpui::point(b.left() + px(3.), b.center().y),
            None,
            Default::default(),
        );
        let target = Definition {
            path: path.into(),
            range: Position { line, utf16: 6 }..Position { line, utf16: 12 },
        };
        cx.update(|w, cx| view.update(cx, |v, cx| v.open_definition(target, w, cx)));
        cx.run_until_parked();
    };
    for path in ["gone.ts", "changed.ts"] {
        jump(cx, path, 0);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.files.enabled && v.files.tabs.is_empty());
            assert!(v.toasts.definition().is_some());
        });
    }
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.state.always_open_definitions_in_file_view = true
        })
    });
    jump(cx, "a.ts", 0);
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            assert!(!v.files.enabled && v.files.tabs.is_empty());
            v.state.always_open_definitions_in_file_view = false;
        })
    });
    jump(cx, "a.ts", 81);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(!v.files.enabled);
            let start = v.selection.unwrap().0;
            assert!(start.side == Side::Base);
            assert_eq!(v.review.files[0].lines[start.line].old, Some(82));
            assert_eq!(v.selected_code().as_deref(), Some("answer"));
            v.jump(0, None, cx);
        })
    });
    cx.run_until_parked();
    jump(cx, "old.ts", 0);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled);
        assert_eq!(v.files.tab().unwrap().path, Path::new("renamed.ts"));
        assert_eq!(v.selection.unwrap().0.line, 1);
        assert_eq!(v.selected_code().as_deref(), Some("answer"));
    });
}
