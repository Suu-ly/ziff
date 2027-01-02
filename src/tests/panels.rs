use super::*;
use crate::{icons::Symbol, viewer::Page};
use gpui::{point, px, size};

pub(super) fn comparison(files: usize) -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("file00.txt"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    for i in 0..files {
        fs::write(
            root.join(format!("file{i:02}.txt")),
            "first\nsecond\n".repeat(25),
        )
        .unwrap();
    }
    commit(root, "changes");
    repo
}

#[gpui::test]
fn saved_review_repair_shows_the_automatic_result(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("review.json");
    let invalid = r#"{"split":"side"}"#;
    fs::write(&path, invalid).unwrap();

    let (view, cx) = open_profile(data.path(), None, cx);

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let toasts = v.review_toasts(cx);
            assert_eq!(toasts.len(), 1);
            assert!(toasts[0].message.contains("repaired review.json"));
            assert!(toasts[0].message.contains("Reset split"));
        })
    });
    assert!(State::load(data.path()).unwrap().split);
    assert_eq!(fs::read_to_string(path).unwrap(), invalid);
}

#[gpui::test]
fn refresh_shows_progress_in_the_button_and_keeps_feedback(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let start_refresh = |cx: &mut gpui::VisualTestContext| {
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| view.update(cx, |v, _| v.comparison_gate = Some(gate)));
        let button = cx.debug_bounds("Refresh").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.update(|_, cx| matches!(view.read(cx).refresh_icon(), Symbol::Loading)));
        let spinner = cx.debug_bounds("Spinner").unwrap();
        assert!(button.contains(&spinner.center()));
        assert!(cx.debug_bounds("Error toast 1").is_none());
        release
    };
    let refresh = |cx: &mut gpui::VisualTestContext| {
        start_refresh(cx).try_send(()).unwrap();
        cx.run_until_parked();
        // GPUI keeps old debug bounds after a spinner disappears.
        assert!(cx.update(|_, cx| matches!(view.read(cx).refresh_icon(), Symbol::Refresh)));
        assert!(cx.debug_bounds("Error text").is_none());
    };
    for split in [true, false] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        refresh(cx);
    }
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    assert!(cx.update(|_, cx| view.read(cx).files.enabled));
    refresh(cx);

    let interrupted = start_refresh(cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.warn("Retry", cx)));
    drop(interrupted);
    advance_animation(cx, 300);
    assert!(cx.update(|_, cx| matches!(view.read(cx).refresh_icon(), Symbol::Refresh)));
    assert!(cx.debug_bounds("Error text").is_some());
    assert!(cx.debug_bounds("Warning text").is_some());
}

#[gpui::test]
fn repository_switch_stages_the_new_tree_and_rolls_back_in_both_views(
    cx: &mut gpui::TestAppContext,
) {
    use crate::navigation::RefSide;
    let first = comparison(1);
    let second = comparison(3);
    run(second.path(), &["branch", "-m", "new-review"]);
    for files in [false, true] {
        let (_data, view, window) = open_view(&first, cx);
        if files {
            window.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.switch_view(true, w, cx);
                    v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Preview, cx);
                })
            });
            window.run_until_parked();
        }
        let start = |window: &mut gpui::VisualTestContext, repo: &tempfile::TempDir| {
            let (release, gate) = async_channel::bounded(1);
            window.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.comparison_gate = Some(gate);
                    v.open_checkout(repo.path().into(), cx);
                    assert_eq!(v.revision_labels(RefSide::Source), ("", None));
                    assert!(matches!(v.refresh_icon(), Symbol::Refresh));
                    assert!(v.startup_elapsed().is_some() && v.incoming.is_none());
                });
                w.draw(cx).clear();
            });
            assert!(window.debug_bounds("Startup tree").is_some());
            assert!(window.debug_bounds("Startup diff").is_some());
            window.run_until_parked();
            release
        };
        let fail = start(window, &second);
        let row = if files { "tracked-2" } else { "sidebar-2" };
        let select = |window: &mut gpui::VisualTestContext| {
            let bounds = window.debug_bounds(row).unwrap();
            window.simulate_click(bounds.center(), Default::default());
            window.run_until_parked();
            window.update(|_, cx| {
                let v = view.read(cx);
                assert!(v.startup_elapsed().is_some());
                assert_eq!(v.revision_labels(RefSide::Source), ("new-review", None));
                assert_eq!(v.review.source, "topic");
                if files {
                    assert_eq!(
                        v.sidebar_snapshot().tab().unwrap().path,
                        Path::new("file02.txt")
                    );
                    assert_eq!(v.files.tab().unwrap().path, Path::new("file00.txt"));
                } else {
                    assert_eq!(v.incoming.as_ref().unwrap().selected, Some(2));
                }
            });
        };
        select(window);
        drop(fail);
        window.run_until_parked();
        window.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.source, "topic");
            assert_eq!(v.state.repo, v.review.root);
            assert!(!v.error.is_empty() && v.startup_elapsed().is_none());
            if files {
                assert_eq!(v.files.tab().unwrap().path, Path::new("file00.txt"));
            }
        });
        let stale = start(window, &second);
        let third = comparison(2);
        let superseded = start(window, &third);
        let ready = start(window, &second);
        window.simulate_keystrokes("cmd-p");
        window.simulate_input("file01");
        window.simulate_keystrokes("enter");
        window.run_until_parked();
        window.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.picker.is_none());
            if files {
                assert_eq!(
                    v.sidebar_snapshot().tab().unwrap().path,
                    Path::new("file01.txt")
                );
            } else {
                assert_eq!(v.incoming.as_ref().unwrap().selected, Some(1));
            }
        });
        select(window);
        ready.try_send(()).unwrap();
        window.run_until_parked();
        stale.try_send(()).unwrap();
        superseded.try_send(()).unwrap();
        window.run_until_parked();
        window.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.source, "new-review");
            assert_eq!(v.files.enabled, files);
            assert!(v.error.is_empty() && v.startup_elapsed().is_none());
            if files {
                assert_eq!(v.files.tab().unwrap().path, Path::new("file02.txt"));
                assert!(v.files.text().is_some());
                // Quick Open kept file01. The sidebar added a preview beside it.
                assert_eq!(v.files.tabs.len(), 2);
                assert_eq!(v.files.tabs[0].path, Path::new("file01.txt"));
                assert_eq!(v.files.preview_tab, Some(v.files.tabs[1].id));
            } else {
                assert_eq!(v.active_file, Some(2));
            }
        });
    }
}

#[gpui::test]
fn filtering_keeps_the_tree_scroll_position(cx: &mut gpui::TestAppContext) {
    let repo = comparison(72);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(800.)));
    let filters = cx.debug_bounds("Filters").unwrap();
    cx.simulate_click(filters.center(), Default::default());
    finish_transition(cx, crate::motion::FILTER_DURATION);

    let (scroll, exclude) = cx.update(|_, cx| {
        let v = view.read(cx);
        (v.tree_scroll().clone(), v.ui.exclude.clone())
    });
    scroll.set_offset(point(px(0.), -scroll.max_offset().height / 2.));
    advance_animation(cx, 0);
    let before = scroll.offset().y;
    assert!(before < px(0.));
    let check_position = |cx: &mut gpui::VisualTestContext, active| {
        advance_animation(cx, 0);
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                assert_eq!(v.active_file, Some(active));
                let frames = v.tree_frames.as_mut().unwrap();
                assert!(!frames.is_empty());
                for (_, offset) in frames.drain(..) {
                    assert_eq!(offset, before);
                }
                assert_eq!(scroll.offset().y, before);
            })
        });
    };
    cx.update(|_, cx| view.update(cx, |v, _| v.tree_frames = Some(Vec::new())));
    let reviewed = cx.debug_bounds("Reviewed files").unwrap();
    cx.simulate_click(reviewed.center(), Default::default());
    check_position(cx, 0);
    assert!(!cx.update(|_, cx| view.read(cx).state.show_reviewed));

    cx.update(|w, cx| exclude.update(cx, |s, cx| s.set_value("file00.txt", w, cx)));
    check_position(cx, 1);

    cx.update(|_, cx| view.update(cx, |v, _| v.tree_frames = None));
    cx.update(|w, cx| exclude.update(cx, |s, cx| s.set_value("file[2-7]*", w, cx)));
    advance_animation(cx, 0);
    let bottom = -scroll.max_offset().height;
    assert!(before < bottom && bottom < px(0.));
    assert_eq!(scroll.offset().y, bottom);

    // Normal diff scrolling and explicit jumps still reveal the selected file.
    cx.update(|_, cx| view.read(cx).scroll.scroll_to(gpui::ListOffset::default()));
    advance_animation(cx, 0);
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), Some(0));
    assert_eq!(scroll.offset().y, px(0.));
    cx.update(|_, cx| view.update(cx, |v, cx| v.jump(19, None, cx)));
    advance_animation(cx, 0);
    assert_eq!(scroll.offset().y, bottom);
}

#[gpui::test]
fn automatic_tree_selection_centers_only_clipped_rows(cx: &mut gpui::TestAppContext) {
    let repo = comparison(72);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1120.), px(694.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_animation(Animation::Side, cx);
            v.toggle_animation(Animation::Workspace, cx);
        })
    });
    for files in [false, true] {
        let navigate = |cx: &mut gpui::VisualTestContext, id| {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    if files {
                        v.open_snapshot_file(
                            Path::new(&format!("file{id:02}.txt")),
                            OpenMode::Preview,
                            cx,
                        );
                    } else {
                        v.jump(id, None, cx);
                    }
                })
            });
            cx.run_until_parked();
        };
        if files {
            cx.simulate_keystrokes("cmd-d");
            cx.run_until_parked();
        } else {
            let button = cx.debug_bounds("Filters").unwrap();
            cx.simulate_click(button.center(), Default::default());
            cx.run_until_parked();
        }
        let scroll = cx.update(|_, cx| view.read(cx).tree_scroll().clone());
        for zoom in [0, 1] {
            cx.update(|w, cx| view.update(cx, |v, cx| v.change_zoom(zoom, w, cx)));
            cx.run_until_parked();
            let h = cx.update(|_, cx| {
                view.read(cx)
                    .state
                    .zoom
                    .px(crate::navigation::TREE_ROW_HEIGHT)
            });
            let viewport = scroll.bounds();
            let centered = |row| {
                let center = h * (row as f32 + 0.5) + scroll.offset().y;
                assert!(
                    (center - viewport.size.height / 2.).abs() <= px(1.),
                    "row {row} at {center:?} in {viewport:?}"
                );
            };
            navigate(cx, 40);
            centered(40);
            let previous = scroll.offset();
            navigate(cx, 41);
            assert_eq!(scroll.offset(), previous);
            // The first half of row 30 is clipped. Direct clicks must not move it.
            scroll.set_offset(point(px(0.), -h * 30.5));
            advance_animation(cx, 0);
            let before = scroll.offset();
            cx.simulate_click(
                point(viewport.center().x, viewport.top() + h * 0.25),
                Default::default(),
            );
            cx.run_until_parked();
            assert_eq!(scroll.offset(), before);
            cx.update(|_, cx| {
                let v = view.read(cx);
                if files {
                    assert_eq!(v.files.tab().unwrap().path, Path::new("file30.txt"));
                } else {
                    assert_eq!(v.active_file, Some(30));
                }
            });
            navigate(cx, 30);
            centered(30);
            scroll.set_offset(point(px(0.), viewport.size.height - h * 35.5));
            advance_animation(cx, 0);
            navigate(cx, 35);
            centered(35);
            navigate(cx, 71);
            assert!((scroll.offset().y + scroll.max_offset().height).abs() < px(0.01));
            navigate(cx, 0);
            assert_eq!(scroll.offset().y, px(0.));
        }
    }
}

#[gpui::test]
fn shortcut_hover_preserves_focus_and_clear_stops_recording(cx: &mut gpui::TestAppContext) {
    use crate::shortcuts::Command;

    const KEY: &str = "Shortcut keys Toggle Review Notes";
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.theme = "GitHub Light".into();
            v.set_theme(w, cx);
            v.open_shortcuts(w, cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 300);
    let row = cx.debug_bounds("Bind Toggle Review Notes").unwrap();
    let key = cx.debug_bounds(KEY).unwrap();
    let clear = cx.debug_bounds("Clear Toggle Review Notes").unwrap();
    for focused in [0, 1] {
        if focused == 1 {
            cx.simulate_keystrokes("down");
        }
        for target in [
            row.center(),
            key.center(),
            clear.center(),
            point(px(1.), px(1.)),
        ] {
            cx.simulate_mouse_move(target, None, Default::default());
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds(KEY), Some(key));
            cx.update(|w, cx| {
                let panel = view.read(cx).shortcut_panel.as_ref().unwrap();
                assert!(panel.rows[focused].is_focused(w));
                assert!(panel.capture.is_none());
            });
        }
    }
    // Tab to Clear and back while the pointer is outside the selected row.
    keyboard::press(cx, "tab");
    cx.update(|w, cx| {
        let panel = view.read(cx).shortcut_panel.as_ref().unwrap();
        assert!(panel.rows[1].contains_focused(w, cx));
        assert!(!panel.rows[1].is_focused(w));
    });
    assert_eq!(cx.debug_bounds(KEY), Some(key));
    keyboard::press(cx, "shift-tab");
    assert_eq!(cx.debug_bounds(KEY), Some(key));
    cx.simulate_keystrokes("enter");
    cx.update(|_, cx| {
        let panel = view.read(cx).shortcut_panel.as_ref().unwrap();
        assert_eq!(panel.capture, Some(Command::Notes));
    });
    cx.simulate_click(clear.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.shortcut_panel.as_ref().unwrap().capture.is_none());
        assert!(v.state.shortcuts.hint(Command::Notes).is_empty());
    });
    // Now disabled, the eraser must not start recording on the enclosing row.
    let disabled = cx.debug_bounds("Clear Toggle Review Notes").unwrap();
    cx.simulate_click(disabled.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(
            view.read(cx)
                .shortcut_panel
                .as_ref()
                .unwrap()
                .capture
                .is_none()
        );
    });
}

#[gpui::test]
fn symbol_hover_closes_when_the_pointer_enters_a_side_panel(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    run(repo.path(), &["commit", "--allow-empty", "-qm", "base"]);
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(repo.path().join("code.ts"), "signal();\n").unwrap();
    commit(repo.path(), "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.side = false;
            v.state.animations.floating = false;
            v.switch_layout(false, cx);
            v.open_panel(Page::Settings, w, cx);
        })
    });
    for (width, panel) in [(1400., "Docked panel"), (1000., "Overlay panel")] {
        cx.simulate_resize(size(px(width), px(760.)));
        cx.run_until_parked();
        let line = cx.debug_bounds("code-0-0-source").unwrap();
        let word = point(line.left() + px(2.), line.center().y);
        cx.simulate_mouse_move(word, None, Default::default());
        cx.run_until_parked();
        // Supply the documentation without requiring an installed language server.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.hover.content = crate::hover::blocks("Signal documentation").into();
                cx.notify();
            })
        });
        cx.run_until_parked();
        let card = cx.debug_bounds("Symbol information").unwrap();
        cx.simulate_mouse_move(card.center(), None, Default::default());
        advance_animation(cx, 150);
        assert!(cx.update(|_, cx| !view.read(cx).hover.content.is_empty()));

        let destination = cx.debug_bounds(panel).unwrap().center();
        cx.simulate_mouse_move(destination, None, Default::default());
        advance_animation(cx, 150);
        assert!(
            cx.update(|_, cx| view.read(cx).hover.content.is_empty()),
            "{panel}"
        );
    }
}

#[gpui::test]
fn find_gap_blocks_selection_until_closed(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let file = cx.debug_bounds("tracked-0").unwrap();
    cx.simulate_click(file.center(), Default::default());
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.toggle_animation(Animation::Floating, cx);
            v.show_find(None, w, cx);
        })
    });
    cx.run_until_parked();
    let find = cx.debug_bounds("Find box").unwrap();
    let line = cx.debug_bounds("code-0-0-source").unwrap();
    let gap = point(find.center().x, find.top() - px(2.));
    assert!(line.contains(&gap), "First line {line:?}, gap {gap:?}");
    cx.simulate_click(gap, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).selection.is_none()));
    cx.update(|w, cx| view.update(cx, |v, cx| v.close_find(w, cx)));
    cx.run_until_parked();
    cx.simulate_click(gap, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).selection.is_some()));
}

#[gpui::test]
fn find_keeps_options_inline_and_yields_to_narrow_panels(cx: &mut gpui::TestAppContext) {
    let repo = comparison(3);
    fs::write(
        repo.path().join("many.txt"),
        ("z".repeat(100) + "\n").repeat(1000),
    )
    .unwrap();
    commit(repo.path(), "many search matches");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_animation(Animation::Side, cx);
            v.toggle_animation(Animation::Floating, cx);
        })
    });
    for page in [Page::Notes, Page::Settings] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.show_find(Some("first\nsecond".into()), w, cx);
                v.open_panel(page, w, cx);
            })
        });
        cx.run_until_parked();
        for (width, overlaps) in [(1080., false), (850., true)] {
            cx.simulate_resize(size(px(width), px(760.)));
            cx.run_until_parked();
            let panel = cx.debug_bounds("Overlay panel").unwrap();
            let find = cx.debug_bounds("Find box").unwrap();
            cx.update(|_, cx| {
                let surface = &view.read(cx).code_surface;
                assert!(surface.covered_at(gpui::point(find.right() + px(2.), find.center().y)));
                assert!(surface.covered_at(gpui::point(find.center().x, find.top() - px(2.))));
                assert!(!surface.covered_at(gpui::point(find.center().x, find.bottom() + px(8.))));
            });
            let field = cx.debug_bounds("Find text input").unwrap();
            assert!(field.size.width >= px(80.));
            assert!(field.size.height > px(22.));
            assert!(cx.debug_bounds("Find match count").unwrap().left() >= field.right());
            for button in ["Match Case", "Whole Word", "Regex", "Close search"] {
                let b = cx.debug_bounds(button).unwrap();
                assert_eq!(b.size, size(px(28.), px(28.)));
                assert!((b.center().y - field.center().y).abs() <= px(1.));
            }
            for (button, icon) in [
                ("Match Case", "Match Case icon"),
                ("Whole Word", "Whole Word icon"),
                ("Regex", "Regex icon"),
            ] {
                let icon = cx.debug_bounds(icon).unwrap();
                assert_eq!(icon.size, size(px(12.), px(12.)));
                assert_eq!(icon.center(), cx.debug_bounds(button).unwrap().center());
            }
            assert_eq!(panel.top(), cx.debug_bounds("Diff pane").unwrap().top());
            if overlaps {
                assert!(!find.intersect(&panel).is_empty());
                let close = cx.debug_bounds("Close search").unwrap().center();
                assert!(panel.contains(&close));
                cx.simulate_click(close, Default::default());
                cx.run_until_parked();
                assert!(cx.update(|_, cx| view.read(cx).find_open));
            } else {
                assert!(find.right() <= panel.left() && find.size.width < px(460.));
            }
        }
    }
    cx.simulate_resize(size(px(1045.), px(760.)));
    cx.run_until_parked();
    let panel = cx.debug_bounds("Overlay panel").unwrap();
    assert!(cx.debug_bounds("Find box").unwrap().right() <= panel.left());
    cx.update(|w, cx| view.update(cx, |v, cx| v.show_find(Some("z".into()), w, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.hits.len(), crate::search::LIMIT);
            assert!(v.hits.truncated);
            v.hit = v.hits.len() - 1;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let panel = cx.debug_bounds("Overlay panel").unwrap();
    let find = cx.debug_bounds("Find box").unwrap();
    let field = cx.debug_bounds("Find text input").unwrap();
    assert!(cx.debug_bounds("Find limit").is_some());
    let count = cx.debug_bounds("Find match count").unwrap();
    assert!(!find.intersect(&panel).is_empty());
    assert!(field.size.width >= px(80.) && field.right() <= count.left());
    assert!(count.size.width > px(64.));
}

#[gpui::test]
fn invoking_find_reveals_the_field_but_escape_still_closes_find_first(
    cx: &mut gpui::TestAppContext,
) {
    let repo = comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(850.), px(760.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.side = false;
            v.state.animations.floating = false;
            v.show_find(Some("second".into()), w, cx);
            v.open_panel(Page::Notes, w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-f");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.find_open && v.page == Page::Review && v.sidebar_slide.is_open());
        assert_eq!(v.ui.find.read(cx).value().as_str(), "second");
        assert!(v.ui.find.read(cx).focus_handle(cx).is_focused(w));
    });
    cx.simulate_keystrokes("cmd-r escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.find_open && v.page == Page::Notes);
        assert!(v.ui.find.read(cx).value().is_empty() && v.hits.is_empty());
    });

    cx.simulate_resize(size(px(1080.), px(760.)));
    cx.simulate_keystrokes("cmd-f");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Notes));
    assert!(
        cx.debug_bounds("Find box").unwrap().right()
            <= cx.debug_bounds("Overlay panel").unwrap().left()
    );

    cx.simulate_keystrokes("cmd-r cmd-f");
    cx.simulate_resize(size(px(850.), px(760.)));
    cx.simulate_input("first");
    assert!(cx.update(|w, cx| {
        view.read(cx)
            .ui
            .find
            .read(cx)
            .focus_handle(cx)
            .is_focused(w)
    }));
    cx.simulate_keystrokes("cmd-= cmd-= cmd-= cmd-= cmd-= cmd-=");
    cx.run_until_parked();
    let check_focus = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert!(v.find_open && !v.sidebar_slide.is_open());
            assert!(v.ui.find.read(cx).focus_handle(cx).is_focused(w));
            assert_eq!(v.ui.find.read(cx).value().as_str(), "first");
        });
        let find = cx.debug_bounds("Find box").unwrap();
        assert!(find.left() >= px(24.) && find.right() <= px(826.));
    };
    check_focus(cx);
    // A manual reopen should survive subsequent renders. Explicitly
    // invoking Find again makes room for the current query.
    cx.simulate_keystrokes("cmd-b");
    advance_animation(cx, 50);
    assert!(cx.update(|_, cx| view.read(cx).sidebar_slide.is_open()));
    let button = cx.debug_bounds("Open Find").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    check_focus(cx);
    cx.simulate_resize(size(px(1600.), px(760.)));
    cx.simulate_keystrokes("cmd-b cmd-f");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).sidebar_slide.is_open()));
    cx.simulate_resize(size(px(850.), px(760.)));
    cx.run_until_parked();
    check_focus(cx);
}

// Schedule the reversal in the future so the slide holds the sampled frame
// while GPUI renders and hit-tests on the wall clock.
fn panel_frame(opening: bool, elapsed: std::time::Duration) -> crate::motion::Slide {
    let start = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut slide = crate::motion::Slide::panel(!opening);
    slide.set_at(opening, start);
    slide.set_at(!opening, start + elapsed);
    slide
}

#[gpui::test]
fn docked_panels_reveal_and_floating_panels_slide_in_both_directions(
    cx: &mut gpui::TestAppContext,
) {
    use crate::motion::PANEL_DURATION;
    use std::time::Duration;

    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    notes::show_notes(&view, cx, &[&"A wrapped comment. ".repeat(100)]);
    for (width, panel) in [(850., "Overlay panel"), (1600., "Docked panel")] {
        cx.simulate_resize(size(px(width), px(640.)));
        for (page, viewport, content) in [
            (Page::Notes, "Notes viewport", "review-note-0"),
            (Page::Settings, "Settings options", "Settings content"),
        ] {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.open_panel(page, w, cx);
                    v.panel_slide.finish();
                })
            });
            cx.run_until_parked();
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    let scroll = if page == Page::Notes {
                        &v.notes_scroll
                    } else {
                        &v.settings_scroll
                    };
                    scroll.set_offset(point(px(0.), px(-127.)));
                    // Keep the diff thumb visible as the panel crosses the outer gap.
                    v.scroll.scroll_to(gpui::ListOffset {
                        item_ix: 2,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
            });
            cx.run_until_parked();
            let full = cx.debug_bounds(panel).unwrap();
            let close = cx.debug_bounds("Close").unwrap();
            let scroll_area = cx.debug_bounds(viewport).unwrap();
            let body = cx.debug_bounds(content).unwrap();
            assert_eq!(full.right(), px(width - 12.));
            assert_eq!(full.size.width, px(360.));

            // Sample either side of the gap and the former scrollbar overlap.
            for (opening, elapsed) in [
                (false, PANEL_DURATION / 2),
                (false, Duration::from_millis(250)),
                (false, Duration::from_millis(260)),
                (false, Duration::from_millis(300)),
                (false, Duration::from_millis(330)),
                (false, Duration::from_millis(390)),
                (true, PANEL_DURATION * 3 / 8),
            ] {
                let progress = cx.update(|_, cx| {
                    view.update(cx, |v, cx| {
                        v.panel_slide = panel_frame(opening, elapsed);
                        cx.notify();
                        v.panel_slide.value()
                    })
                });
                cx.run_until_parked();
                let frame = cx.debug_bounds(panel).unwrap();
                let shift = frame.origin - full.origin;
                assert_eq!(cx.debug_bounds("Close"), Some(close + shift));
                assert_eq!(cx.debug_bounds(viewport), Some(scroll_area + shift));
                assert_eq!(cx.debug_bounds(content), Some(body + shift));
                let travel = (px(width) - full.left()) * (1. - progress);
                if panel == "Docked panel" {
                    let gutter = cx.debug_bounds("Diff gutter").unwrap();
                    assert!((gutter.right() - (full.left() + travel)).abs() <= px(0.5));
                    // The gutter reaches the outer margin only after the panel vanishes.
                    assert_eq!(frame.right(), full.right());
                    assert_eq!(frame.left(), gutter.right().min(full.right()));
                } else {
                    assert_eq!(frame.size, full.size);
                    assert!(frame.right() > px(width));
                    assert!((shift.x - travel).abs() <= px(1.));
                }
                if opening && panel == "Docked panel" {
                    // The close button straddles the clip. Its hidden part is
                    // still inside the window, in the 12 dp right margin.
                    let hidden = point(frame.right() + px(4.), close.center().y);
                    assert!((close + shift).contains(&hidden));
                    cx.simulate_click(hidden, Default::default());
                    cx.run_until_parked();
                    assert!(cx.update(|_, cx| view.read(cx).page == page));
                }
                if opening {
                    // The bottom of the viewport must still receive input during the reveal.
                    cx.simulate_event(gpui::ScrollWheelEvent {
                        position: point(frame.center().x, frame.bottom() - px(4.)),
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(16.))),
                        ..Default::default()
                    });
                    cx.run_until_parked();
                    assert!(cx.debug_bounds(content).unwrap().top() > body.top());
                }
            }
        }
    }
}

#[gpui::test]
fn animation_settings_settle_running_motion_and_persist(cx: &mut gpui::TestAppContext) {
    let old: State = serde_json::from_str("{}").unwrap();
    assert!(old.animations.workspace && old.animations.floating && old.animations.side);
    let repo = comparison(2);
    let (data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.show_find(None, w, cx);
            v.open_panel(Page::Settings, w, cx);
            v.toggle_sidebar(w, cx);
            assert!(v.workspace.has_outgoing());
            v.toggle_animation(Animation::Workspace, cx);
            assert!(!v.workspace.has_outgoing());
            assert!(v.find_slide.moving() && v.panel_slide.moving());
            v.toggle_animation(Animation::Floating, cx);
            assert!(!v.find_slide.moving());
            assert!(v.sidebar_slide.moving());
            v.toggle_animation(Animation::Side, cx);
            assert!(!v.sidebar_slide.moving() && !v.panel_slide.moving());
            assert_eq!(v.panel_slide.value(), 1.);
            v.close_panel(w, cx);
            v.close_find(w, cx);
            assert_eq!((v.panel_slide.value(), v.find_slide.value()), (0., 0.));
            v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    let prefs = State::load(data.path()).unwrap().preferences.animations;
    assert!(!prefs.side && !prefs.workspace && !prefs.floating);
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled && v.files.tab().is_none());
    });
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && !v.workspace.has_outgoing());
    });
    cx.simulate_keystrokes("cmd-d cmd-p cmd-w");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert!(view.read(cx).picker.is_some());
        view.update(cx, |v, cx| v.toggle_animation(Animation::Workspace, cx));
    });
    cx.simulate_keystrokes("escape cmd-w");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && v.workspace.has_outgoing());
    });
}

#[gpui::test]
fn picker_entry_runs_once_per_opening(cx: &mut gpui::TestAppContext) {
    let repo = comparison(80);
    let (_data, view, cx) = open_view(&repo, cx);
    let bounds = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("Quick Open").unwrap();
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    let initial = bounds(cx);
    assert!((initial.size.width - px(512. * 0.97)).abs() <= px(1.));
    assert_eq!(initial.top(), px(64.));
    assert!((initial.center().x - px(610.)).abs() < px(1.));
    advance_animation(cx, 75);
    let middle = bounds(cx);
    assert!(middle.size.width > initial.size.width && middle.size.width < px(512.));
    cx.simulate_input("file");
    cx.run_until_parked();
    assert_eq!(bounds(cx), middle);
    // Keyboard navigation during entry must keep the selected result on screen.
    for _ in 1..80 {
        cx.simulate_keystrokes("down");
    }
    advance_animation(cx, 75);
    let final_bounds = bounds(cx);
    let last = cx.debug_bounds("quick-file-79").unwrap();
    assert!((last.bottom() + px(8.) - final_bounds.bottom()).abs() <= px(1.));
    assert_eq!(final_bounds.size.width, px(512.));
    cx.simulate_keystrokes("escape cmd-p");
    cx.run_until_parked();
    assert_eq!(bounds(cx), initial);
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle_animation(Animation::Floating, cx)));
    cx.run_until_parked();
    assert_eq!(bounds(cx), final_bounds);
    cx.simulate_keystrokes("escape cmd-p");
    cx.run_until_parked();
    assert_eq!(bounds(cx), final_bounds);
}

#[gpui::test]
fn quick_open_keeps_the_last_page_while_matching(cx: &mut gpui::TestAppContext) {
    let repo = comparison(40);
    let (_data, view, cx) = open_view(&repo, cx);
    for files in [false, true] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.switch_view(files, w, cx);
                v.open_picker(w, cx);
            })
        });
        cx.run_until_parked();
        advance_animation(cx, 250);
        for _ in 0..14 {
            cx.simulate_keystrokes("down");
        }
        cx.run_until_parked();
        let bounds = cx.debug_bounds("Quick Open").unwrap();
        let row = cx.debug_bounds("quick-file-14").unwrap();
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| view.update(cx, |v, _| v.picker_gate = Some(gate)));
        cx.update(|w, cx| {
            let input = view.read(cx).ui.quick.clone();
            input.update(cx, |s, cx| s.set_value("14", w, cx));
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("Quick Open"), Some(bounds));
        assert_eq!(cx.debug_bounds("quick-file-14"), Some(row));
        cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            assert!(picker.pending.is_some());
            assert_eq!(picker.results.len(), 40);
            assert_eq!(picker.selected, 14);
        });
        release.try_send(()).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            assert_eq!(picker.results.as_ref(), &[14]);
            assert_eq!(picker.selected, 0);
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

fn icon_ink_inset(path: &str) -> f32 {
    use gpui::AssetSource;
    use resvg::{tiny_skia, usvg};
    let asset = crate::icons::TablerAssets.load(path).unwrap().unwrap();
    let tree = usvg::Tree::from_data(&asset, &Default::default()).unwrap();
    // Supersample the actual stroke-adjusted asset to measure its painted left edge.
    let mut pixels = tiny_skia::Pixmap::new(768, 768).unwrap();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(32., 32.),
        &mut pixels.as_mut(),
    );
    pixels
        .pixels()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.alpha() > 127)
        .map(|(index, _)| index % 768)
        .min()
        .unwrap() as f32
        / 768.
}

#[gpui::test]
fn find_notices_align_with_match_case_icon_at_every_zoom(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    fs::write(
        repo.path().join("many.txt"),
        ("z".repeat(100) + "\n").repeat(101),
    )
    .unwrap();
    commit(repo.path(), "exceed the Find limit");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.show_find(None, w, cx)));
    advance_animation(cx, 250);
    let regex = cx.debug_bounds("Regex").unwrap();
    cx.simulate_click(regex.center(), Default::default());
    cx.run_until_parked();
    let triangle_inset = icon_ink_inset("tabler/12/alert-triangle.svg");
    let case_inset = icon_ink_inset("tabler/12/letter-case.svg");
    for (query, icon, text) in [
        ("[", "Error icon", "Error text"),
        (".", "Warning icon", "Warning text"),
    ] {
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(query);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.ui.find.read(cx).value().as_str(), query);
            if query == "[" {
                assert!(
                    v.search_error
                        .as_ref()
                        .unwrap()
                        .contains("unclosed character class")
                );
            } else {
                assert!(v.hits.truncated);
            }
        });
        for family in crate::fonts::InterfaceFont::ALL {
            for (theme, width) in [("GitHub Light", 1220.), ("GitHub Dark", 710.)] {
                for step in [0, -1, -1, 1, 1, 1, 1, 1, 1, 1, 1] {
                    let zoom = cx.update(|w, cx| {
                        view.update(cx, |v, cx| {
                            v.state.theme = theme.into();
                            v.state.interface_font = family;
                            v.set_theme(w, cx);
                            v.change_zoom(step, w, cx);
                            v.state.zoom
                        })
                    });
                    cx.simulate_resize(size(zoom.px(width), zoom.px(760.)));
                    cx.run_until_parked();
                    let icon = cx.debug_bounds(icon).unwrap();
                    let text = cx.debug_bounds(text).unwrap();
                    let options = cx.debug_bounds("Find options").unwrap();
                    assert!((text.top() - options.bottom()).abs() <= px(1.));
                    let case_icon = cx.debug_bounds("Match Case icon").unwrap();
                    let visible_start = case_icon.left() + case_icon.size.width * case_inset;
                    let painted_left = icon.left() + icon.size.width * triangle_inset
                        - zoom.px(crate::interface::find_ui::TRIANGLE_INSET);
                    assert!(
                        (painted_left - visible_start).abs() <= px(1.),
                        "{family:?} {theme} {zoom:?}: {painted_left:?} vs {visible_start:?}"
                    );
                    assert!((icon.size.width - zoom.px(12.)).abs() <= px(1.));
                    assert!((text.left() - icon.right() - zoom.px(8.)).abs() <= px(1.));
                    assert!((icon.center().y - text.top() - zoom.px(9.)).abs() <= px(1.));
                    assert!(text.right() <= cx.debug_bounds("Find box").unwrap().right());
                }
            }
        }
    }
    let before = cx.debug_bounds("Warning icon").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.hits.truncated = false;
            v.search_error = Some("Invalid regex. ".repeat(12));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let after = cx.debug_bounds("Error icon").unwrap();
    let wrapped = cx.debug_bounds("Error text").unwrap();
    assert_eq!(before, after);
    assert!(wrapped.size.height > px(36.));
    assert!(wrapped.right() <= cx.debug_bounds("Find box").unwrap().right());
}

#[gpui::test]
fn commit_rows_protect_time_sha_and_counts_and_show_details_only_by_keyboard(
    cx: &mut gpui::TestAppContext,
) {
    let repo = comparison(1);
    let author = "Isabella Fernández de la Cruz-Watanabe de Albuquerque and the Checkout Team";
    run(repo.path(), &["config", "user.name", author]);
    fs::write(repo.path().join("file00.txt"), "replacement\n".repeat(1208)).unwrap();
    commit(
        repo.path(),
        "Preserve the selected payment method when retrying a failed checkout after a network timeout",
    );
    let (_data, view, cx) = open_view(&repo, cx);
    groups::click(cx, "Source commit");
    advance_animation(cx, 150);
    let row = cx.debug_bounds("commit-0").unwrap();
    let title = cx.debug_bounds("Commit title 0").unwrap();
    let age = cx.debug_bounds("Commit age 0").unwrap();
    let name = cx.debug_bounds("Commit author 0").unwrap();
    let sha = cx.debug_bounds("Commit SHA 0").unwrap();
    let counts = cx.debug_bounds("Commit counts 0").unwrap();
    let worktree = cx.debug_bounds("Uncommitted counts").unwrap();
    assert_eq!(row.size.height, px(60.));
    assert_eq!(title.top() - row.top(), px(12.));
    assert_eq!(age.top() - title.bottom(), px(4.));
    assert_eq!(age.left(), title.left());
    assert_eq!(name.left() - age.right(), px(12.));
    assert!(sha.left() - name.right() >= px(12.));
    assert!(counts.left() - title.right() >= px(8.));
    assert_eq!(sha.right(), counts.right());
    assert_eq!(sha.top(), age.top());
    assert_eq!(counts.right(), worktree.right());
    assert_eq!(counts.center().y, title.center().y);
    cx.simulate_mouse_move(row.center(), None, Default::default());
    advance_animation(cx, 600);
    assert!(cx.debug_bounds("Commit details").is_none());
    assert!(cx.debug_bounds("Hover tooltip").is_none());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let details = cx.debug_bounds("Commit details").unwrap();
    assert!(!details.intersects(&row));
    cx.update(|_, cx| assert!(view.read(cx).review.pins.source.is_none()));
    cx.simulate_mouse_move(
        row.center() + point(px(3.), px(0.)),
        None,
        Default::default(),
    );
    cx.run_until_parked();
    assert!(cx.debug_bounds("Commit details").is_none());
    cx.simulate_input("Albuquerque");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(&*view.read(cx).picker.as_ref().unwrap().results, &[0]));
    assert!(cx.debug_bounds("Commit details").is_none());
}

pub(super) fn assert_count_skeleton(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let pending = cx.debug_bounds(selector).unwrap();
    let added = cx.debug_bounds("Additions skeleton").unwrap();
    let removed = cx.debug_bounds("Deletions skeleton").unwrap();
    assert_eq!(pending.size, size(px(56.), px(16.)));
    assert_eq!(added.size, size(px(28.), px(10.)));
    assert_eq!(removed.size, size(px(20.), px(10.)));
    assert_eq!(added.left(), pending.left());
    assert_eq!(removed.right(), pending.right());
    assert_eq!(added.center().y, pending.center().y);
    assert_eq!(removed.center().y, pending.center().y);
}

#[gpui::test]
fn commit_counts_skeleton_keeps_the_short_sha_in_place(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    groups::click(cx, "Source commit");
    advance_animation(cx, 150);
    let sha = cx.debug_bounds("Commit SHA 0").unwrap();
    let counts = cx.debug_bounds("Commit counts 0").unwrap();
    assert_eq!(sha.right(), counts.right());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let picker = v.picker.as_mut().unwrap();
            picker.counts = Default::default();
            picker.loading_counts = true;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let pending = cx.debug_bounds("Commit counts 0").unwrap();
    assert_count_skeleton(cx, "Commit counts 0");
    assert_eq!(pending.right(), counts.right());
    assert_eq!(pending.top(), counts.top());
    assert_eq!(cx.debug_bounds("Commit SHA 0"), Some(sha));
    advance_animation(cx, 500);
    assert_count_skeleton(cx, "Commit counts 0");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.picker.as_mut().unwrap().loading_counts = false;
            cx.notify();
        });
    });
    cx.run_until_parked();
    // GPUI retains old debug selectors. Check the count slot that both states draw.
    assert_ne!(pending.size.width, counts.size.width);
    assert_eq!(cx.debug_bounds("Commit counts 0"), Some(counts));
    assert_eq!(cx.debug_bounds("Commit SHA 0"), Some(sha));
}

#[gpui::test]
fn commit_pickers_separate_latest_from_the_pinnable_tip_on_both_sides(
    cx: &mut gpui::TestAppContext,
) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = comparison(1);
    run(
        repo.path(),
        &["commit", "--allow-empty", "-qm", "Latest changes"],
    );
    let (_data, view, cx) = open_view(&repo, cx);
    for side in [RefSide::Source, RefSide::Target] {
        let field = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.pick_revision(PickerKind::Commit(side), w, cx);
                v.ui.commits.clone()
            })
        });
        cx.run_until_parked();
        let tip = cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            assert_eq!(
                picker.results.len(),
                if side == RefSide::Source { 4 } else { 2 }
            );
            picker.commits[0].clone()
        });
        for query in ["Latest", &tip.subject, &tip.author, "", &tip.sha] {
            cx.update(|w, cx| field.update(cx, |s, cx| s.set_value(query.to_owned(), w, cx)));
            cx.run_until_parked();
            cx.update(|_, cx| {
                let picker = view.read(cx).picker.as_ref().unwrap();
                let latest = picker.actions.latest.unwrap();
                assert_eq!(
                    picker.results.contains(&latest),
                    matches!(query, "" | "Latest")
                );
                if query != "Latest" || tip.subject.contains("Latest") {
                    assert_eq!(picker.results.iter().filter(|&&id| id == 0).count(), 1);
                }
            });
        }
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(side.pin(&view.read(cx).review.pins), Some(tip.sha.as_str())));
    }
}

#[gpui::test]
fn delayed_picker_queries_keep_the_page_and_confirm_only_the_latest(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = comparison(16);
    for i in 0..12 {
        run(
            repo.path(),
            &[
                "commit",
                "--allow-empty",
                "-qm",
                &format!("Checkpoint {i:02}"),
            ],
        );
        run(repo.path(), &["branch", &format!("review-{i:02}")]);
    }
    let (_data, view, cx) = open_view(&repo, cx);
    for (kind, title, query) in [
        (PickerKind::Files, "Quick Open", "file04"),
        (
            PickerKind::Branch(RefSide::Source),
            "Branch picker",
            "review-11",
        ),
        (
            PickerKind::Commit(RefSide::Source),
            "Commit picker",
            "Checkpoint 04",
        ),
    ] {
        let field = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if kind == PickerKind::Files {
                    v.open_picker(w, cx);
                } else {
                    v.pick_revision(kind, w, cx);
                }
                match kind {
                    PickerKind::Files | PickerKind::External => v.ui.quick.clone(),
                    PickerKind::Branch(_) => v.ui.branches.clone(),
                    PickerKind::Commit(_) => v.ui.commits.clone(),
                }
            })
        });
        cx.run_until_parked();
        advance_animation(cx, 250);
        let start = cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().selected);
        for _ in 0..10 {
            cx.simulate_keystrokes("down");
        }
        cx.run_until_parked();
        let page = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| {
                let p = view.read(cx).picker.as_ref().unwrap();
                (p.results.clone(), p.selected, p.scroll.offset())
            })
        };
        let delayed = |cx: &mut gpui::VisualTestContext, value: &'static str| {
            let (release, gate) = async_channel::bounded(1);
            cx.update(|w, cx| {
                view.update(cx, |v, _| v.picker_gate = Some(gate));
                field.update(cx, |s, cx| s.set_value(value, w, cx));
            });
            cx.run_until_parked();
            assert!(cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().pending.is_some()));
            release
        };
        let original = page(cx);
        assert_eq!(original.1, (start + 10).min(original.0.len() - 1));
        assert!(original.2.y < px(0.));
        let full = cx.debug_bounds(title).unwrap();
        let stale = delayed(cx, "e");
        let empty = delayed(cx, "no-candidate-for-this-query");
        assert_eq!(page(cx), original);
        assert_eq!(cx.debug_bounds(title), Some(full));
        empty.try_send(()).unwrap();
        cx.run_until_parked();
        assert!(page(cx).0.is_empty());
        let small = cx.debug_bounds(title).unwrap();
        let latest = delayed(cx, query);
        stale.try_send(()).unwrap();
        cx.run_until_parked();
        assert!(page(cx).0.is_empty());
        assert_eq!(cx.debug_bounds(title), Some(small));
        cx.simulate_keystrokes("enter");
        latest.try_send(()).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.picker.is_none(), "{kind:?}");
            match kind {
                PickerKind::External => unreachable!(),
                PickerKind::Files => assert_eq!(v.active_file, Some(4)),
                PickerKind::Branch(_) => assert_eq!(v.review.source, query),
                PickerKind::Commit(_) => assert!(v.review.pins.source.is_some()),
            }
        });
    }
}

#[gpui::test]
fn find_seeds_only_from_selected_code_in_both_views(cx: &mut gpui::TestAppContext) {
    use gpui::MouseButton;
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let query = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().to_string())
    };
    for files in [false, true] {
        if files {
            cx.simulate_keystrokes("cmd-d");
            cx.run_until_parked();
            advance_animation(cx, 500);
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Preview, cx)
                })
            });
            cx.run_until_parked();
        }
        let line = cx.update(|_, cx| {
            view.read(cx)
                .code_file(0)
                .unwrap()
                .lines
                .iter()
                .position(|l| l.new == Some(1))
                .unwrap()
        });
        let code = cx
            .debug_bounds(["code-0-0-source", "code-0-1-source", "code-0-2-source"][line])
            .unwrap();
        let position = point(code.left() + px(8.), code.center().y);
        cx.simulate_click(position, Default::default());
        assert!(cx.update(|_, cx| view.read(cx).selection.is_some_and(|(a, b)| a == b)));
        cx.simulate_keystrokes("cmd-f");
        assert!(query(cx).is_empty());
        cx.simulate_input("manual");
        cx.simulate_keystrokes("cmd-f");
        assert_eq!(query(cx), "manual");
        cx.simulate_keystrokes("escape");
        advance_animation(cx, 250);
        let button = cx.debug_bounds("Open Find").unwrap();
        cx.simulate_click(button.center(), Default::default());
        assert!(query(cx).is_empty());
        cx.simulate_keystrokes("escape");
        advance_animation(cx, 250);
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_mouse_up(position, MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-f");
        assert_eq!(query(cx), "first");
        cx.simulate_keystrokes("escape");
        advance_animation(cx, 250);
        let end = point(code.left() + px(25.), position.y);
        cx.simulate_mouse_down(position, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        let expected = cx.update(|_, cx| view.read(cx).selected_code().unwrap());
        assert!(!expected.is_empty() && expected.len() < 5);
        cx.simulate_click(button.center(), Default::default());
        assert_eq!(query(cx), expected);
        cx.simulate_keystrokes("escape");
        advance_animation(cx, 250);
    }
}

#[gpui::test]
fn repeated_empty_note_saves_flash_in_place(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.begin_file_note(0, w, cx)));
    advance_animation(cx, 300);
    let save = |cx: &mut gpui::VisualTestContext| {
        let button = cx.debug_bounds("Save note").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
    };
    save(cx);
    assert!(toast_flashes(&view, cx).is_empty());
    advance_animation(cx, 300);
    let initial = cx.debug_bounds("Warning toast 1").unwrap();
    save(cx);
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(1, 1.)]);
    advance_animation(cx, 123);
    let fading = toast_flashes(&view, cx);
    assert!((fading[0].1 - 0.5).abs() < 0.001);
    save(cx);
    assert_eq!(toast_flashes(&view, cx), fading);
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(1, 1.)]);
    assert_eq!(cx.debug_bounds("Warning toast 1"), Some(initial));
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [1]);
    advance_animation(cx, 246);
    assert!(toast_flashes(&view, cx).is_empty());
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle_animation(Animation::Floating, cx)));
    save(cx);
    advance_animation(cx, 54);
    assert!(toast_flashes(&view, cx).is_empty());
}

#[gpui::test]
fn invalid_repository_toast_persists_until_dismissed_and_can_recur(cx: &mut gpui::TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (_data, view, cx) = open_view(&directory, cx);
    advance_animation(cx, 12_000);
    let reason = cx.update(|_, cx| view.read(cx).error.clone());
    assert!(!reason.is_empty());
    assert!(cx.debug_bounds("Couldn’t load comparison").is_some());
    assert!(cx.debug_bounds("Choose repository").is_some());
    let close = cx.debug_bounds("Dismiss toast 1").unwrap();
    assert!(
        cx.debug_bounds("Error toast 1")
            .unwrap()
            .contains(&close.center())
    );
    assert!(cx.debug_bounds("Error text").unwrap().right() <= close.left());
    cx.simulate_click(close.center(), Default::default());
    advance_animation(cx, 300);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.error, reason);
        assert!(v.toasts.ids().is_empty());
    });
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [2]);
    assert!(toast_flashes(&view, cx).is_empty());
    advance_animation(cx, 300);
    cx.update(|_, cx| view.update(cx, |v, cx| v.background_refresh(cx)));
    cx.run_until_parked();
    assert!(toast_flashes(&view, cx).is_empty());
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(2, 1.)]);
}

#[gpui::test]
fn save_and_editor_errors_stack_independently_of_success(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    let path = data.path().join("preferences.json");
    fs::rename(&path, data.path().join("original.json")).unwrap();
    fs::create_dir(&path).unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.save();
            assert!(v.error.contains("Could not save"));
            v.open_file(0, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.error.contains("Could not launch"), "{}", v.error);
            v.save();
            v.open_file(0, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [1, 2]);
    advance_animation(cx, 54);
    // Both failures repeated, but only the editor was opened explicitly.
    assert_eq!(toast_flashes(&view, cx), [(2, 1.)]);
    advance_animation(cx, 246);
    for theme in ["GitHub Light", "GitHub Dark"] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                v.path_success("Opened in VS Code", "file00.txt".into(), cx);
            })
        });
        cx.run_until_parked();
        assert!(toast_flashes(&view, cx).is_empty());
        advance_animation(cx, 3500);
        let id = cx.update(|_, cx| *view.read(cx).toasts.ids().last().unwrap());
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.path_success("Opened in VS Code", "file00.txt".into(), cx)
            })
        });
        cx.run_until_parked();
        advance_animation(cx, 54);
        assert_eq!(toast_flashes(&view, cx), [(id, 1.)]);
        advance_animation(cx, 3945);
        let icon = cx.debug_bounds("Success icon").unwrap();
        let text = cx.debug_bounds("Success text").unwrap();
        assert!((text.left() - icon.right() - px(8.)).abs() <= px(1.));
        assert!((text.top() + px(9.) - icon.center().y).abs() <= px(1.));
        assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids().len()), 3);
        advance_animation(cx, 1);
        advance_animation(cx, 300);
        assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [1, 2]);
    }
    let close = cx.debug_bounds("Dismiss toast 1").unwrap();
    cx.simulate_click(close.center(), Default::default());
    advance_animation(cx, 300);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [2]);
}

#[gpui::test]
fn opening_a_new_path_replaces_only_the_matching_editor_toast(cx: &mut gpui::TestAppContext) {
    let repo = comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let first = repo.path().join("a/main.rs");
    let second = repo.path().join("b/main.rs");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.path_success("Opened in VS Code", first.clone(), cx);
            v.path_success("File path copied", "a/main.rs".into(), cx);
            v.path_success("Opened in Cursor", first.clone(), cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 3500);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.path_success("Opened in VS Code", second.clone(), cx);
            assert_eq!(v.toasts.ids(), [2, 3, 4]);
            let frames = v.review_toasts(cx);
            assert_eq!(frames[2].progress, 0.);
            assert!(frames.iter().all(|frame| frame.flash.is_none()));
        })
    });
    advance_animation(cx, 800);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [4]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.path_success("Opened in VS Code", second, cx)));
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(4, 1.)]);
    advance_animation(cx, 3946);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.review_toasts(cx)[0].exiting);
            v.path_success("Opened in VS Code", first, cx);
            assert_eq!(v.toasts.ids(), [5]);
        })
    });
}

#[gpui::test]
fn timed_toasts_can_be_dismissed_independently(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.warn("Retry", cx);
            v.path_success("File path copied", "file00.txt".into(), cx);
            v.show_definition_notice(cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 300);
    for (selector, remaining) in [
        ("Dismiss toast 2", &[1, 3][..]),
        ("Dismiss toast 3", &[1][..]),
        ("Dismiss toast 1", &[][..]),
    ] {
        let close = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(close.center(), Default::default());
        cx.run_until_parked();
        advance_animation(cx, 300);
        assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), remaining);
    }
}

#[gpui::test]
fn toast_padding_pauses_expiry_and_protects_the_row_through_exit(cx: &mut gpui::TestAppContext) {
    let repo = comparison(36);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.warn("Cannot load", cx)));
    cx.run_until_parked();
    advance_animation(cx, 300);
    let card = cx.debug_bounds("Warning toast 1").unwrap();
    let padding = point(px(100.), card.top() + px(5.));
    let active = cx.update(|_, cx| view.read(cx).active_file);
    cx.simulate_mouse_move(padding, None, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 8500);
    assert_eq!(cx.debug_bounds("Warning toast 1"), Some(card));
    cx.simulate_click(padding, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), active);
    let close = cx.debug_bounds("Dismiss toast 1").unwrap();
    cx.simulate_click(close.center(), Default::default());
    advance_animation(cx, 40);
    let exiting = cx.debug_bounds("Warning toast 1").unwrap();
    assert!(cx.update(|_, cx| view.update(cx, |v, cx| v.review_toasts(cx)[0].exiting)));
    cx.simulate_click(point(px(100.), exiting.top() + px(5.)), Default::default());
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), active);
    advance_animation(cx, 300);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    cx.simulate_click(padding, Default::default());
    cx.run_until_parked();
    assert_ne!(cx.update(|_, cx| view.read(cx).active_file), active);
}

#[gpui::test]
fn toast_padding_and_dismiss_button_scale_with_zoom(cx: &mut gpui::TestAppContext) {
    let (_data, view, cx) = open_view(&Path::new(""), cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            v.report_error("Could not open this repository. ".repeat(4));
            v.path_success("Opened in VS Code", "file00.txt".into(), cx);
        })
    });
    for step in [0, -1, 1, 1, 1] {
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(step, w, cx);
                v.state.zoom
            })
        });
        cx.run_until_parked();
        let check = |actual: gpui::Pixels, expected| {
            assert!(
                (actual - zoom.px(expected)).abs() <= px(1.),
                "{actual:?} vs {expected} at {zoom:?}"
            );
        };
        for (selector, icon, text, close, glyph) in [
            (
                "Error toast 1",
                "Error icon",
                "Error text",
                "Dismiss toast 1",
                "Dismiss icon 1",
            ),
            (
                "Success toast 2",
                "Success icon",
                "Success text",
                "Dismiss toast 2",
                "Dismiss icon 2",
            ),
        ] {
            let card = cx.debug_bounds(selector).unwrap();
            let icon = cx.debug_bounds(icon).unwrap();
            let text = cx.debug_bounds(text).unwrap();
            check(card.left(), 16.);
            check(icon.left() - card.left(), 16.);
            check(text.top() - card.top(), 12.);
            check(card.bottom() - text.bottom(), 12.);
            if selector == "Success toast 2" {
                check(card.size.height, 42.);
            } else {
                assert!(text.size.height > zoom.px(18.));
            }
            let close = cx.debug_bounds(close).unwrap();
            let glyph = cx.debug_bounds(glyph).unwrap();
            check(card.right() - close.right(), 12.);
            check(card.right() - glyph.right(), 16.);
            check(close.center().y - text.top(), 9.);
            check(close.left() - text.right(), 4.);
            for side in [close.size.width, close.size.height] {
                check(side, 20.);
            }
            for side in [glyph.size.width, glyph.size.height] {
                check(side, 12.);
            }
        }
    }
}

#[gpui::test]
fn toast_stays_at_window_edge_and_clears_blame_only_when_needed(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            v.report_error("Could not refresh".into());
            v.blame_line(0, Side::Source, 1, cx);
        })
    });
    cx.run_until_parked();
    let toast = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("Error toast 1").unwrap();
    let initial = toast(cx);
    assert_eq!(initial.left(), px(16.));
    assert_eq!(initial.bottom(), px(884.));
    assert!(initial.right() < cx.debug_bounds("Line blame").unwrap().left());

    for page in [Page::Notes, Page::Settings, Page::Review] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.toggle_sidebar(w, cx);
                if page == Page::Review {
                    v.close_panel(w, cx);
                } else {
                    v.open_panel(page, w, cx);
                }
            })
        });
        advance_animation(cx, 150);
        assert_eq!(toast(cx), initial);
        advance_animation(cx, 300);
        assert_eq!(toast(cx), initial);
    }

    for step in [0, 1, 1] {
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(step, w, cx);
                v.state.zoom
            })
        });
        for width in [430., 1220.] {
            cx.simulate_resize(size(px(width), px(680.)));
            cx.run_until_parked();
            let card = toast(cx);
            let pill = cx.debug_bounds("Diff attribution").unwrap();
            assert!((card.left() - zoom.px(16.)).abs() <= px(1.));
            if width == 430. {
                assert!(card.right() > pill.left());
                assert!((pill.top() - card.bottom() - zoom.px(8.)).abs() <= px(1.));
            } else {
                assert!(card.right() < pill.left());
                assert!((px(680.) - card.bottom() - zoom.px(16.)).abs() <= px(1.));
            }
        }
    }
}

#[gpui::test]
fn editor_dialog_centers_and_confirms_only_the_local_copy(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    // Force a fallback checkout with different contents.
    run(repo.path(), &["switch", "-q", "main"]);
    let show = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.animations.floating = false;
                v.open_file(0, cx);
            })
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_some()));
        assert!(cx.debug_bounds("Open anyway").is_some());
        assert!(cx.debug_bounds("Open snapshot").is_none());
        assert!(!data.path().join("Snapshots").exists());
    };
    show(cx);
    for width in [1220., 480.] {
        cx.simulate_resize(size(px(width), px(680.)));
        cx.run_until_parked();
        let dialog = cx.debug_bounds("Editor dialog").unwrap();
        assert_eq!(dialog.center(), point(px(width / 2.), px(340.)));
        assert!(dialog.contains(&cx.debug_bounds("Open anyway").unwrap().center()));
    }
    let cancel = cx.debug_bounds("Cancel").unwrap().center();
    cx.simulate_click(cancel, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
    show(cx);
    cx.simulate_click(point(px(10.), px(10.)), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
    show(cx);
    keyboard::press(cx, "tab");
    assert!(cx.update(|w, cx| view.read(cx).editor_cancel_focus.is_focused(w)));
    keyboard::press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
    assert!(cx.update(|_, cx| view.read(cx).error.is_empty()));
    show(cx);
    let confirm = cx.debug_bounds("Open anyway").unwrap().center();
    cx.simulate_click(confirm, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
    // The simulated launcher never runs an external application.
    assert!(cx.update(|_, cx| view.read(cx).error.contains("Could not launch")));
    fs::remove_file(repo.path().join("file00.txt")).unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_file(0, cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).error.clone()),
        "Couldn’t open file00.txt. No local copy was found."
    );
    assert!(!data.path().join("Snapshots").exists());
}

#[gpui::test]
fn tall_toast_stack_scrolls_to_every_close_button(cx: &mut gpui::TestAppContext) {
    let (_data, view, cx) = open_view(&Path::new(""), cx);
    cx.simulate_resize(size(px(900.), px(320.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.change_zoom(1, w, cx);
            v.report_error("Git could not load the requested branch. ".repeat(45));
            v.report_error("Another failure".into());
            cx.notify();
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 300);
    let newer = cx.debug_bounds("Dismiss toast 2").unwrap();
    assert!(newer.bottom() < px(320.));
    let earlier = cx.debug_bounds("Dismiss toast 1").unwrap();
    assert!(earlier.top() < px(0.));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(newer.center().x, px(160.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(5000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let older = cx.debug_bounds("Dismiss toast 1").unwrap();
    assert!(
        older.top() > px(0.) && older.bottom() < px(320.),
        "{older:?}"
    );
    cx.simulate_click(older.center(), Default::default());
    advance_animation(cx, 300);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [2]);
    assert_eq!(cx.debug_bounds("Dismiss toast 2"), Some(newer));
}

#[gpui::test]
fn upper_warning_exits_within_its_slot_while_lower_one_is_paused(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.warn("First", cx);
            v.warn("Second", cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 300);
    let first = cx.debug_bounds("Warning toast 1").unwrap();
    let second = cx.debug_bounds("Warning toast 2").unwrap();
    assert!(first.bottom() < second.top());
    cx.simulate_mouse_move(second.center(), None, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 7700);
    advance_animation(cx, 150);
    let top = cx.debug_bounds("Warning toast 1").unwrap().top();
    assert!(top > first.top() && top < first.bottom());
    assert_eq!(cx.debug_bounds("Warning toast 2"), Some(second));
    advance_animation(cx, 150);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [2]);
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_animation(crate::store::Animation::Floating, cx);
            v.warn("Third", cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("Warning toast 3").unwrap().bottom(),
        second.bottom()
    );
    advance_animation(cx, 8000);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
}

#[gpui::test]
fn simultaneous_exits_keep_only_the_last_toast_moving_offscreen(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.warn("First", cx);
            v.warn("Second", cx);
            v.warn("First", cx);
        })
    });
    cx.run_until_parked();
    assert!(toast_flashes(&view, cx).is_empty());
    advance_animation(cx, 300);
    let lower = cx.debug_bounds("Warning toast 2").unwrap();
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [1, 2]);
    advance_animation(cx, 7700);
    advance_animation(cx, 150);
    let first = cx.debug_bounds("Warning toast 1").unwrap();
    let second = cx.debug_bounds("Warning toast 2").unwrap();
    assert!(first.top() < lower.bottom() && second.top() > lower.bottom());
    assert_eq!(second.size, lower.size);
    advance_animation(cx, 150);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
}

#[gpui::test]
fn duplicate_warning_refreshes_pauses_and_reverses(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let show = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.warn("Retry", cx)));
        cx.run_until_parked();
    };
    let card = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("Warning toast 1").unwrap();
    show(cx);
    advance_animation(cx, 7000);
    let full = card(cx);
    show(cx);
    assert_eq!(card(cx), full);
    advance_animation(cx, 7500);
    assert_eq!(card(cx), full);
    cx.simulate_mouse_move(full.center(), None, Default::default());
    cx.run_until_parked();
    show(cx);
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(1, 1.)]);
    advance_animation(cx, 9500);
    assert_eq!(card(cx), full);
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 7999);
    assert_eq!(card(cx), full);
    advance_animation(cx, 1);
    advance_animation(cx, 60);
    let exiting = card(cx);
    assert!(exiting.top() > full.top());
    show(cx);
    assert_eq!(card(cx), exiting);
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(1, 1.)]);
    advance_animation(cx, 246);
    assert_eq!(card(cx), full);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [1]);
}

#[gpui::test]
fn install_toast_changes_in_place_without_extending_its_deadline(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::*, Tools, install::Status};
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    // Drive the shared server through its stages without a real download.
    let begin = |cx: &mut gpui::VisualTestContext, adapter| {
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                v.state.animations.floating = false;
                v.server_notices.requested(adapter);
            })
        });
    };
    let stage = |cx: &mut gpui::VisualTestContext, adapter, status| {
        cx.update(|_, cx| {
            let server = view.read(cx).language_servers[&adapter].clone();
            server.update(cx, |s, cx| {
                s.status = status;
                cx.notify();
            });
        });
        cx.run_until_parked();
    };
    let current = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).server_notices.current())
    };

    begin(cx, Rust);
    stage(cx, Rust, Status::Checking);
    assert_eq!(current(cx), None);
    stage(cx, Rust, Status::Installing("Downloading"));
    assert!(cx.debug_bounds("Installing language server").is_some());
    let button = cx.debug_bounds("Open Settings").unwrap();
    advance_animation(cx, 3000);
    stage(cx, Rust, Status::Installing("Verifying"));
    cx.simulate_mouse_move(button.center(), None, Default::default());
    stage(cx, Rust, Status::Ready(Tools::new("rust-analyzer".into())));
    assert!(cx.debug_bounds("Installed language server").is_some());
    assert_eq!(cx.debug_bounds("Open Settings"), Some(button));
    advance_animation(cx, 9000);
    assert_eq!(current(cx), Some(Rust));
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    advance_animation(cx, 4999);
    assert_eq!(current(cx), Some(Rust));
    advance_animation(cx, 1);
    assert_eq!(current(cx), None);

    begin(cx, Go);
    stage(cx, Go, Status::Installing("Compiling"));
    assert_eq!(current(cx), Some(Go));
    advance_animation(cx, 8000);
    stage(cx, Go, Status::Installing("Installing"));
    assert_eq!(current(cx), None);
    stage(cx, Go, Status::Ready(Tools::new("gopls".into())));
    assert_eq!(current(cx), None);

    begin(cx, Python);
    stage(cx, Python, Status::Checking);
    stage(cx, Python, Status::Ready(Tools::new("ty".into())));
    assert_eq!(current(cx), None);
    begin(cx, Kotlin);
    stage(cx, Kotlin, Status::Installing("Downloading"));
    advance_animation(cx, 7900);
    stage(cx, Kotlin, Status::Failed("offline".into()));
    assert!(cx.debug_bounds("Missing language server").is_some());
    advance_animation(cx, 7999);
    assert_eq!(current(cx), Some(Kotlin));
    advance_animation(cx, 1);
    assert_eq!(current(cx), None);
}

#[gpui::test]
fn only_the_window_starting_an_automatic_install_shows_a_toast(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::*, install::Status};
    use gpui::AppContext;
    let repo = comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    let mut other = None;
    cx.add_window_view(|w, cx| {
        let viewer = cx.new(|cx| crate::viewer::Viewer::new(data.path().into(), w, cx));
        other = Some(viewer.clone());
        gpui_component::Root::new(viewer, w, cx)
    });
    let other = other.unwrap();
    cx.update(|_, cx| {
        let server = view.read(cx).language_servers[&Python].clone();
        assert_eq!(server, other.read(cx).language_servers[&Python]);
        for window in [&view, &other] {
            window.update(cx, |v, cx| assert!(v.server_ready(Python, cx).is_some()));
        }
        assert!(matches!(server.read(cx).status, Status::Checking));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).server_notices.current(), Some(Python));
        assert_eq!(other.read(cx).server_notices.current(), None);
        let server = view.read(cx).language_servers[&Kotlin].clone();
        server.update(cx, |s, cx| s.install(cx));
        other.update(cx, |v, cx| assert!(v.server_ready(Kotlin, cx).is_some()));
    });
    cx.run_until_parked();
    advance_animation(cx, 8400);
    advance_animation(cx, 300);
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).server_notices.current(), None);
        assert_eq!(other.read(cx).server_notices.current(), None);
    });
}

#[gpui::test]
fn missing_server_notices_queue_pause_and_reveal_settings(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::*, install::Status};
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let check = |cx: &mut gpui::VisualTestContext, adapter| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.server_ready(adapter, cx);
            })
        });
        cx.run_until_parked();
    };
    check(cx, Python);
    let start = cx.debug_bounds("Server toast").unwrap();
    assert_eq!(start.top(), px(900.));
    advance_animation(cx, 150);
    let middle = cx.debug_bounds("Server toast").unwrap();
    advance_animation(cx, 150);
    let end = cx.debug_bounds("Server toast").unwrap();
    assert_eq!(start.size, end.size);
    assert_eq!(start.left(), end.left());
    assert_eq!(middle.left(), end.left());
    assert_eq!(end.bottom(), px(884.));
    assert_eq!(end.left(), px(16.));
    let expected = start.top() + (end.top() - start.top()) * 0.9506;
    assert!((middle.top() - expected).abs() <= px(1.));
    let notice = cx.debug_bounds("Missing language server").unwrap();
    advance_animation(cx, 2700);
    cx.simulate_mouse_move(notice.center(), None, Default::default());
    cx.run_until_parked();
    check(cx, Kotlin);
    advance_animation(cx, 9000);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        Some(Python)
    );
    assert_eq!(cx.debug_bounds("Missing language server").unwrap(), notice);
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 4999);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        Some(Python)
    );
    assert_eq!(cx.debug_bounds("Missing language server").unwrap(), notice);
    advance_animation(cx, 1);
    // Timeout starts the exit. The next server waits until this card is offscreen.
    assert_eq!(cx.debug_bounds("Server toast").unwrap(), end);
    advance_animation(cx, 150);
    let exiting = cx.debug_bounds("Server toast").unwrap();
    assert_eq!(exiting.size, end.size);
    assert_eq!(exiting.left(), end.left());
    let expected = end.top() + (start.top() - end.top()) * 0.9506;
    assert!((exiting.top() - expected).abs() <= px(1.));
    advance_animation(cx, 149);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        Some(Python)
    );
    advance_animation(cx, 1);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        Some(Kotlin)
    );
    assert_eq!(cx.debug_bounds("Server toast").unwrap().top(), px(900.));
    advance_animation(cx, 300);
    let kotlin = cx.debug_bounds("Server toast").unwrap();
    let settings = cx.debug_bounds("Open Settings").unwrap();
    cx.simulate_click(settings.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Settings));
    assert_eq!(cx.debug_bounds("Server toast").unwrap(), kotlin);
    advance_animation(cx, 150);
    let expected = kotlin.top() + (start.top() - kotlin.top()) * 0.9506;
    assert!((cx.debug_bounds("Server toast").unwrap().top() - expected).abs() <= px(1.));
    advance_animation(cx, 150);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        None
    );
    let row = cx.debug_bounds("Language server group-kotlin-lsp").unwrap();
    let panel = cx.debug_bounds("Settings options").unwrap();
    assert!(
        row.top() >= panel.top() - px(1.) && row.bottom() <= panel.bottom(),
        "{row:?} {panel:?}"
    );
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.page == Page::Settings);
        assert!(matches!(
            v.language_servers[&Kotlin].read(cx).status,
            Status::Failed(_)
        ));
        v.language_servers[&Go]
            .clone()
            .update(cx, |s, cx| s.remove(cx));
    });
    check(cx, Go);
    check(cx, Kotlin);
    check(cx, Python);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        None
    );
}

#[gpui::test]
fn dismissing_a_server_toast_advances_the_queue_without_opening_settings(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::LanguageAdapter::{Kotlin, Python};
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    for adapter in [Python, Kotlin] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.server_ready(adapter, cx);
            })
        });
        cx.run_until_parked();
    }
    for adapter in [Python, Kotlin] {
        advance_animation(cx, 300);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).server_notices.current()),
            Some(adapter)
        );
        let close = cx.debug_bounds("Dismiss server toast").unwrap();
        cx.simulate_click(close.center(), Default::default());
        cx.run_until_parked();
        advance_animation(cx, 300);
        assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
    }
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        None
    );
}

#[gpui::test]
fn server_toast_fits_narrow_windows_without_motion(cx: &mut gpui::TestAppContext) {
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(420.), px(680.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            v.server_ready(crate::lsp::LanguageAdapter::Swift, cx);
        })
    });
    cx.run_until_parked();
    for theme in ["GitHub Light", "GitHub Dark"] {
        for step in [0, -1, -1, 1, 1, 1, 1, 1, 1, 1, 1] {
            let zoom = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.state.theme = theme.into();
                    v.set_theme(w, cx);
                    v.change_zoom(step, w, cx);
                    v.state.zoom
                })
            });
            cx.run_until_parked();
            let toast = cx.debug_bounds("Server toast").unwrap();
            let close = cx.debug_bounds("Dismiss server toast").unwrap();
            let button = cx.debug_bounds("Open Settings").unwrap();
            let message = cx.debug_bounds("Warning text").unwrap();
            assert!(toast.left() >= px(0.) && toast.top() >= px(0.), "{toast:?}");
            assert!((toast.bottom() + zoom.px(16.) - px(680.)).abs() <= px(1.));
            assert!((message.top() - toast.top() - zoom.px(12.)).abs() <= px(1.));
            assert!((toast.bottom() - button.bottom() - zoom.px(12.)).abs() <= px(1.));
            assert!(message.bottom() <= button.top() && button.bottom() <= toast.bottom());
            assert!((toast.right() - close.right() - zoom.px(12.)).abs() <= px(1.));
            assert!((close.left() - message.right() - zoom.px(4.)).abs() <= px(1.));
            assert!(button.right() <= toast.right());
            assert!((button.size.height - zoom.px(32.)).abs() <= px(1.));
        }
    }
    advance_animation(cx, 8000);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).server_notices.current()),
        None
    );
}

#[gpui::test]
fn server_toast_reverses_in_place_and_stops_accepting_clicks(cx: &mut gpui::TestAppContext) {
    use crate::lsp::{LanguageAdapter::Python, Tools, install::Status};
    let repo = comparison(1);
    for (theme, zoom_step) in [("GitHub Light", -1), ("GitHub Dark", 1)] {
        let (_data, view, window) = open_view(&repo, cx);
        window.simulate_resize(size(px(540.), px(740.)));
        window.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                for _ in 0..6 {
                    v.change_zoom(zoom_step, w, cx);
                }
                v.server_ready(Python, cx);
            })
        });
        window.run_until_parked();
        advance_animation(window, 120);
        let entering = window.debug_bounds("Server toast").unwrap();
        let message = window.debug_bounds("Warning text").unwrap();
        let button = window.debug_bounds("Open Settings").unwrap();
        window.update(|_, cx| {
            let server = view.read(cx).language_servers[&Python].clone();
            server.update(cx, |server, cx| {
                server.status = Status::Ready(Tools::new("ty".into()));
                cx.notify();
            });
        });
        window.run_until_parked();
        assert_eq!(window.debug_bounds("Server toast"), Some(entering));
        assert_eq!(window.debug_bounds("Open Settings"), Some(button));
        assert!(button.center().y < px(740.));
        window.simulate_click(button.center(), Default::default());
        window.run_until_parked();
        assert!(window.update(|_, cx| view.read(cx).page == Page::Review));
        advance_animation(window, 50);
        let exiting = window.debug_bounds("Server toast").unwrap();
        assert!(exiting.top() > entering.top());
        assert_eq!(exiting.left(), entering.left());
        assert_eq!(exiting.size, entering.size);
        assert_eq!(
            window.debug_bounds("Warning text").unwrap().size,
            message.size
        );
        advance_animation(window, 250);
        assert_eq!(
            window.update(|_, cx| view.read(cx).server_notices.current()),
            None
        );
    }
}

#[gpui::test]
fn definition_warnings_share_a_three_second_toast(cx: &mut gpui::TestAppContext) {
    use crate::lsp::LanguageAdapter::Python;
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    for files in [false, true] {
        if files {
            cx.simulate_keystrokes("cmd-d");
            cx.run_until_parked();
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Preview, cx);
                    v.review.source_worktree = Some(repo.path().to_owned());
                })
            });
            advance_animation(cx, 250);
        }
        for server in [false, true] {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    if server {
                        v.server_ready(Python, cx);
                    }
                    v.show_definition_notice(cx);
                })
            });
            advance_animation(cx, 1500);
            let initial = cx.debug_bounds("Definition notice").unwrap();
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    if server {
                        v.missing_server(Python, cx);
                    } else {
                        v.show_definition_notice(cx);
                    }
                })
            });
            advance_animation(cx, 54);
            assert_eq!(toast_flashes(&view, cx).is_empty(), server);
            advance_animation(cx, 2945);
            let toast = cx.debug_bounds("Definition notice").unwrap();
            assert_eq!(initial.right(), toast.right());
            assert_eq!(initial.bottom(), toast.bottom());
            assert!(cx.debug_bounds("Warning icon").is_some());
            if files {
                assert!(toast.right() < cx.debug_bounds("File attribution").unwrap().left());
            }
            cx.update(|_, cx| {
                let v = view.read(cx);
                assert_eq!(v.server_notices.current(), None);
                let message = v.toasts.definition().unwrap();
                assert_eq!(message.contains("Python"), server);
                assert_eq!(v.toasts.ids().len(), 1);
            });
            advance_animation(cx, 1);
            assert!(cx.update(|_, cx| view.read(cx).toasts.definition().is_none()));
            if files {
                assert!(cx.debug_bounds("File attribution").is_some());
            }
        }
    }
}

fn picker_comparison() -> tempfile::TempDir {
    let repo = comparison(12);
    for i in 0..10 {
        let name = format!("revision-{i:02}-{}", "long-name-".repeat(9));
        run(repo.path(), &["commit", "--allow-empty", "-qm", &name]);
        run(repo.path(), &["branch", &name]);
    }
    repo
}

#[gpui::test]
fn picker_rows_start_at_the_field_and_keep_bottom_padding(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    use gpui::MouseButton;
    let repo = picker_comparison();
    for (kind, first, ninth, last) in [
        (
            PickerKind::Files,
            "quick-file-0",
            "quick-file-8",
            "quick-file-11",
        ),
        (
            PickerKind::Branch(RefSide::Source),
            "ref-0",
            "ref-8",
            "ref-11",
        ),
        (
            PickerKind::Commit(RefSide::Source),
            "worktree-11",
            "commit-6",
            "commit-10",
        ),
    ] {
        let (_data, view, cx) = open_view(&repo, cx);
        cx.simulate_resize(size(px(510.), px(680.)));
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.animations.floating = false;
                if kind == PickerKind::Files {
                    v.open_picker(w, cx);
                } else {
                    // Put the current branch at row zero for this top-edge geometry test.
                    if matches!(kind, PickerKind::Branch(_)) {
                        v.review.source = v.review.refs[0].name.clone();
                    }
                    v.pick_revision(kind, w, cx);
                }
            })
        });
        cx.run_until_parked();
        let (scroll, count) = cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            (picker.scroll.clone(), picker.results.len())
        });
        let wheel = |cx: &mut gpui::VisualTestContext, delta| {
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: scroll.bounds().center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), delta)),
                ..Default::default()
            });
            cx.run_until_parked();
        };
        for theme in ["GitHub Light", "GitHub Dark"] {
            for step in [0, -1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
                let zoom = cx.update(|w, cx| {
                    view.update(cx, |v, cx| {
                        v.state.theme = theme.into();
                        v.set_theme(w, cx);
                        v.change_zoom(step, w, cx);
                        v.state.zoom
                    })
                });
                cx.run_until_parked();
                // Revision pickers use the trigger bounds measured at the new zoom.
                cx.update(|w, cx| w.draw(cx).clear());
                let viewport = scroll.bounds();
                let gap = zoom.px(8.);
                let row = cx.debug_bounds(first).unwrap();
                assert_eq!(viewport, cx.debug_bounds("Picker viewport").unwrap());
                assert_eq!(
                    viewport.top(),
                    cx.debug_bounds("Picker search").unwrap().bottom()
                );
                assert!((row.top() - viewport.top()).abs() <= px(1.));
                let extent = row.size.height * count + gap;
                assert!(
                    (scroll.max_offset().height + viewport.size.height - extent).abs() <= px(1.)
                );

                // The last three pixels of a row must survive until the separator.
                wheel(cx, viewport.top() + px(3.) - row.bottom());
                let tail = cx.debug_bounds(first).unwrap();
                assert!(
                    (tail.bottom() - scroll.bounds().top() - px(3.)).abs() <= px(1.),
                    "{kind:?} {theme} {zoom:?} {viewport:?} {row:?} -> {tail:?}, scroll {:?}",
                    scroll.offset()
                );
                wheel(cx, extent);
            }
        }

        assert!(cx.debug_bounds(last).is_none());
        wheel(cx, px(-10.));
        let viewport = scroll.bounds();
        let start = point(viewport.right() - px(4.), viewport.top() + px(20.));
        let end = point(start.x, viewport.bottom() - px(1.));
        cx.simulate_mouse_move(start, None, Default::default());
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        cx.run_until_parked();
        assert_eq!(-scroll.offset().y, scroll.max_offset().height);
        assert_eq!(
            cx.debug_bounds(last).unwrap().bottom(),
            viewport.bottom() - px(8.)
        );

        for (key, edge) in [
            ("up", px(0.)),
            ("down", scroll.max_offset().height),
            ("up", px(0.)),
        ] {
            for _ in 0..count {
                cx.simulate_keystrokes(key);
            }
            cx.run_until_parked();
            assert_eq!(-scroll.offset().y, edge);
        }
        // At the top, the first eight pixels of row nine are already interactive.
        let partial = cx.debug_bounds(ninth).unwrap();
        assert_eq!(partial.top(), viewport.bottom() - px(8.));
        cx.simulate_click(
            point(partial.center().x, viewport.bottom() - px(2.)),
            Default::default(),
        );
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
    }
}

#[gpui::test]
fn branch_warning_keeps_one_gap_before_results(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 300);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.picker.as_mut().unwrap().branch_warning = Some("Remote unavailable".into());
            cx.notify();
        })
    });
    cx.run_until_parked();
    let field = cx.debug_bounds("Picker search").unwrap();
    let warning = cx.debug_bounds("Warning text").unwrap();
    let viewport = cx.debug_bounds("Picker viewport").unwrap();
    assert_eq!(warning.top(), field.bottom());
    assert_eq!(viewport.top() - warning.bottom(), px(8.));
    assert_eq!(cx.debug_bounds("ref-0").unwrap().top(), viewport.top());
}

#[test]
fn picker_keeps_a_distant_pinned_commit_centered_during_entry() {
    use crate::navigation::{FilePicker, PickerLayout};
    let mut picker = FilePicker::new(None);
    picker.default_results = (0..10_000).collect();
    picker.current_revision = Some(9_500);
    picker.show_all();
    for scale in [0.97, 0.985, 1.] {
        let layout = PickerLayout {
            notice_height: px(0.),
            row_height: px(60.) * scale,
            bottom_padding: px(8.) * scale,
            viewport: px(488.) * scale,
        };
        let rows = picker.prepare_viewport(layout);
        assert_eq!(rows, 9_496..9_505);
        let middle = layout.row_top(picker.selected) + layout.row_height / 2.;
        assert!((middle + picker.scroll.offset().y - layout.viewport / 2.).abs() <= px(0.5));
    }
}

#[gpui::test]
fn picker_entrances_share_final_geometry_in_narrow_windows(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = picker_comparison();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(510.), px(780.)));
    cx.run_until_parked();
    for (kind, popup, prefix) in [
        (PickerKind::Files, "Quick Open", "quick-file"),
        (PickerKind::Branch(RefSide::Source), "Branch picker", "ref"),
        (
            PickerKind::Commit(RefSide::Source),
            "Commit picker",
            "commit",
        ),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if kind == PickerKind::Files {
                    v.open_picker(w, cx);
                } else {
                    v.pick_revision(kind, w, cx);
                }
            })
        });
        cx.run_until_parked();
        let last = cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            picker.results[7]
        });
        let selector: &'static str = Box::leak(format!("{prefix}-{last}").into_boxed_str());
        let mut frames = Vec::new();
        let mut previous = 0;
        for ms in [0, 75, 149, 150, 200] {
            advance_animation(cx, ms - previous);
            previous = ms;
            frames.push((
                cx.debug_bounds(popup).unwrap(),
                cx.debug_bounds("Picker placeholder").unwrap(),
                cx.debug_bounds(selector).unwrap(),
            ));
        }
        let (panel, hint, row) = frames[3];
        assert_eq!(panel.size.width, px(494.));
        assert_eq!(frames[3], frames[4]);
        assert!(panel.left() >= px(8.) && panel.right() <= px(502.));
        for (ms, (current, placeholder, last)) in [0, 75, 149, 150, 200].into_iter().zip(frames) {
            let factor = 0.97
                + 0.03 * crate::motion::entrance_progress(std::time::Duration::from_millis(ms));
            assert!((current.size.width - panel.size.width * factor).abs() <= px(1.));
            assert!((current.size.height - panel.size.height * factor).abs() <= px(1.));
            for (now, end) in [(placeholder, hint), (last, row)] {
                let expected = current.origin + (end.origin - panel.origin) * factor;
                assert!((now.left() - expected.x).abs() <= px(1.1));
                assert!(
                    (now.top() - expected.y).abs() <= px(1.1),
                    "{kind:?} at {ms}: {now:?} vs {expected:?}"
                );
            }
        }
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

fn check_scroll_edges(
    cx: &mut gpui::VisualTestContext,
    viewport: &'static str,
    first: &'static str,
    last: &'static str,
    bottom_padding: gpui::Pixels,
) {
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(viewport)
        .unwrap_or_else(|| panic!("{viewport}"));
    let wheel = |cx: &mut gpui::VisualTestContext, delta| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: bounds.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    let start = cx.debug_bounds(first).unwrap();
    assert!(
        (start.top() - bounds.top()).abs() <= px(1.),
        "{viewport}: {start:?} {bounds:?}"
    );
    wheel(cx, px(-6.));
    let partial = cx.debug_bounds(first).unwrap();
    assert!(
        (partial.top() - bounds.top() + px(6.)).abs() <= px(1.),
        "{viewport}: {partial:?} {bounds:?}"
    );
    wheel(cx, px(-50000.));
    let end = cx.debug_bounds(last).unwrap();
    assert!(
        (end.bottom() - bounds.bottom() + bottom_padding).abs() <= px(1.),
        "{viewport}: {end:?} {bounds:?}"
    );
    wheel(cx, px(50000.));
    assert_eq!(cx.debug_bounds(first).unwrap().top(), start.top());
}

#[gpui::test]
fn scrollable_panel_insets_travel_with_the_content(cx: &mut gpui::TestAppContext) {
    let repo = comparison(2);
    for (theme, step, times) in [
        ("GitHub Light", -1, 2),
        ("GitHub Dark", 1, 6),
        ("GitHub Dark", 0, 1),
    ] {
        let (_data, view, cx) = open_view(&repo, cx);
        cx.simulate_resize(size(px(610.), px(520.)));
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.animations.side = false;
                v.state.animations.floating = false;
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                for _ in 0..times {
                    v.change_zoom(step, w, cx);
                }
                v.hover.anchor = point(px(12.), px(8.));
                v.hover.content =
                    crate::hover::blocks(&"A paragraph with **documentation**.\n\n".repeat(45))
                        .into();
                cx.notify();
                v.state.zoom
            })
        });
        check_scroll_edges(
            cx,
            "Hover viewport",
            "Hover content",
            "Hover content",
            px(0.),
        );
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.hover.reset();
                v.show_test_choices();
                cx.notify();
            })
        });
        check_scroll_edges(
            cx,
            "Definition viewport",
            "Definition content",
            "Definition content",
            px(0.),
        );
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.hover.reset();
                v.open_shortcuts(w, cx);
            })
        });
        cx.simulate_resize(size(px(610.), px(370.)));
        check_scroll_edges(
            cx,
            "Shortcut viewport",
            "First shortcut",
            "Last shortcut",
            zoom.px(8.),
        );
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.close_shortcuts(w, cx);
                v.open_panel(Page::Settings, w, cx);
            })
        });
        cx.simulate_resize(size(px(850.), px(540.)));
        check_scroll_edges(
            cx,
            "Settings options",
            "Settings content",
            "Settings content",
            px(0.),
        );
    }
}
