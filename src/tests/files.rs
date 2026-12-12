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
    tree.update_paths([path, Path::new("a/other.rs"), Path::new("root.rs")].into_iter());
    assert_eq!(tree.visible_row(0), None);
    assert_eq!(tree.visible_row(2), Some(1));
    assert_eq!(tree.reveal(0, path), Some(2));
    assert_eq!(tree.visible_row(2), Some(4));
    tree.toggle(Path::new("a/b"));
    assert_eq!(tree.visible_row(0), None);
    assert_eq!(tree.visible_row(2), Some(3));
    assert_eq!(tree.reveal(0, path), Some(2));
    assert_eq!(tree.reveal(0, path), Some(2));
    tree.update_paths(std::iter::empty());
    assert_eq!(tree.reveal(0, path), None);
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
        repo: root.into(),
        exclude: "*.rs".into(),
        ..State::default()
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
                .rows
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
        target.resolve(data.path()).unwrap().canonicalize().unwrap(),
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
    assert_eq!(
        cx.debug_bounds("tab-close-glyph-a/same.rs").unwrap().size,
        size(px(10.), px(10.))
    );
    let close = cx.debug_bounds("close-a/same.rs").unwrap();
    assert_eq!(
        close.left() - cx.debug_bounds("tab-label-a/same.rs").unwrap().right(),
        px(4.)
    );
    for font in crate::fonts::InterfaceFont::ALL {
        cx.update(|_, cx| view.update(cx, |v, cx| v.select_interface_font(font, cx)));
        cx.run_until_parked();
        draw_tab_geometry(cx);
        let text = cx.debug_bounds("tab-label-a/same.rs").unwrap();
        let icon = cx.debug_bounds("tab-icon-a/same.rs").unwrap();
        let close = cx.debug_bounds("close-a/same.rs").unwrap();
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
    click(cx, "tracked-0", false);
    click(cx, "folder-b", false);
    click(cx, "tracked-1", true);
    click(cx, "tracked-0", false);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 2);
        let file = v.files.text().unwrap();
        assert_eq!(file.path, Path::new("a/same.rs"));
        assert_eq!(file.lines[1].text, "fn stable() {}");
        assert!(!file.lines[1].tokens.is_empty());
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
    let snapshot = target.resolve(data.path()).unwrap();
    assert_eq!(
        fs::read_to_string(&snapshot).unwrap(),
        "// a\nfn stable() {}\n"
    );
    assert!(fs::metadata(&snapshot).unwrap().permissions().readonly());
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
    assert_eq!(
        fs::read(binary.resolve(data.path()).unwrap()).unwrap(),
        [0, 1, 2]
    );
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.close_file_tab(v.files.active.unwrap(), w, cx);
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
        assert_ne!(viewer.colors.border, viewer.colors.panel);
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
    assert_eq!(label.size.height, px(18.));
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
                std::thread::sleep(std::time::Duration::from_millis(6));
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
        finish_transition(cx, crate::motion::NOTE_TRANSFER_DURATION);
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
