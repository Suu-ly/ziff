use super::*;
use crate::viewer::Page;
use gpui::{point, px, size};

fn comparison(files: usize) -> tempfile::TempDir {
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
                        v.open_snapshot_file(Path::new(&format!("file{id:02}.txt")), false, cx);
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
fn find_keeps_options_inline_and_moves_above_narrow_panels(cx: &mut gpui::TestAppContext) {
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
                v.open_panel(page, w, cx);
                v.show_find(Some("first\nsecond".into()), w, cx);
            })
        });
        cx.run_until_parked();
        for (width, above) in [(1080., false), (850., true)] {
            cx.simulate_resize(size(px(width), px(760.)));
            cx.run_until_parked();
            let panel = cx.debug_bounds("Overlay panel").unwrap();
            let find = cx.debug_bounds("Find box").unwrap();
            let field = cx.debug_bounds("Find text input").unwrap();
            assert!(field.size.width >= px(80.));
            assert!(field.size.height > px(22.));
            assert!(cx.debug_bounds("Find match count").unwrap().left() >= field.right());
            for button in ["Match Case", "Whole Word", "Regex", "Close search"] {
                let b = cx.debug_bounds(button).unwrap();
                assert_eq!(b.size, size(px(28.), px(28.)));
                assert!((b.center().y - field.center().y).abs() <= px(1.));
            }
            if above {
                assert!(find.bottom() <= panel.top());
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
            assert_eq!(v.hits.len(), 100_000);
            v.hit = v.hits.len() - 1;
            cx.notify();
        })
    });
    cx.run_until_parked();
    let panel = cx.debug_bounds("Overlay panel").unwrap();
    let find = cx.debug_bounds("Find box").unwrap();
    let field = cx.debug_bounds("Find text input").unwrap();
    let count = cx.debug_bounds("Find match count").unwrap();
    assert!(find.bottom() <= panel.top());
    assert!(field.size.width >= px(80.) && field.right() <= count.left());
    assert!(count.size.width > px(64.));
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
            v.open_snapshot_file(Path::new("file00.txt"), false, cx);
        })
    });
    cx.run_until_parked();
    let prefs = State::load(data.path()).unwrap().animations;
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
    assert!((initial.size.width - px(544. * 0.97)).abs() <= px(1.));
    assert_eq!(initial.top(), px(64.));
    assert!((initial.center().x - px(610.)).abs() < px(1.));
    advance_animation(cx, 75);
    let middle = bounds(cx);
    assert!(middle.size.width > initial.size.width && middle.size.width < px(544.));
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
    assert_eq!(final_bounds.size.width, px(544.));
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
