use super::*;
use crate::viewer::Page;
use gpui::{px, size};

fn sample_review() -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    run(root, &["config", "diff.suppressBlankEmpty", "true"]);
    fs::write(root.join("a.ts"), "first\n\nbefore\n\nlast\n").unwrap();
    fs::write(root.join("before.rs"), "fn example() {}\n".repeat(120)).unwrap();
    fs::write(root.join("script.py"), "if flag:\n    run()\n").unwrap();
    fs::write(root.join("config.yaml"), "values:\n  item: 1\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::rename(root.join("before.rs"), root.join("after.rs")).unwrap();
    fs::write(root.join("a.ts"), "first\n\nafter\n\nlast\n").unwrap();
    fs::write(root.join("script.py"), "if flag:\nrun()\n").unwrap();
    fs::write(root.join("config.yaml"), "values:\nitem: 1\n").unwrap();
    fs::write(root.join("hidden.test.ts"), "export const hidden = 1;\n").unwrap();
    commit(root, "changes");
    repo
}

#[test]
fn git_preserves_blank_lines_and_cancels_at_publication() {
    let repo = sample_review();
    let request = || git::Comparison {
        root: repo.path(),
        source: "feature",
        target: "main",
        remote: Default::default(),
        pins: Default::default(),
        loaded: None,
    };
    let published = std::cell::Cell::new(false);
    let result = git::compare_with_progress(
        request(),
        || !published.get(),
        |_, files| {
            assert_eq!(files.len(), 5);
            published.set(true);
        },
    );
    assert!(published.get() && result.is_err());
    let review = git::compare_with_progress(request(), || true, |_, _| {}).unwrap();
    let file = &review.files[0];
    assert_eq!(file.name(), "a.ts");
    let line = file.lines.iter().find(|l| l.text == "last").unwrap();
    assert_eq!((line.old, line.new), (Some(5), Some(5)));
    assert!(file.lines.iter().all(|l| l.tokens.is_empty()));
    for name in ["script.py", "config.yaml"] {
        let file = review.files.iter().find(|f| f.name() == name).unwrap();
        assert!(file.compact.as_ref().unwrap().hides_indentation);
    }
}

#[gpui::test]
fn empty_checkout_offers_a_chooser(cx: &mut gpui::TestAppContext) {
    let (_data, view, cx) = open_view(&std::path::PathBuf::new(), cx);
    assert!(cx.update(|_, cx| view.read(cx).pending.is_none()));
    assert!(cx.debug_bounds("Choose repository").is_some());
}

#[gpui::test]
fn filters_preserve_the_last_valid_review_and_reveal_indentation(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let (data, view, cx) = open_view(&repo, cx);
    assert!(cx.update(|_, cx| view.read(cx).hidden_indentation));
    cx.simulate_resize(size(px(850.), px(540.)));
    for theme in ["GitHub Light", "GitHub Dark"] {
        for direction in [0, -1, -1, 1, 1, 1, 1, 1, 1, 1, 1] {
            let zoom = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.state.theme = theme.into();
                    v.set_theme(w, cx);
                    v.change_zoom(direction, w, cx);
                    v.state.zoom
                })
            });
            cx.run_until_parked();
            let icon = cx.debug_bounds("Warning icon").unwrap();
            let text = cx.debug_bounds("Warning text").unwrap();
            assert!((icon.size.width - zoom.px(12.)).abs() <= px(1.));
            assert!((text.left() - icon.right() - zoom.px(8.)).abs() <= px(1.));
            assert!((text.top() + zoom.px(9.) - icon.center().y).abs() <= px(1.));
            assert!(cx.debug_bounds("Show whitespace").unwrap().right() <= px(850.));
        }
    }
    let button = cx.debug_bounds("Show whitespace").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| !view.read(cx).hidden_indentation && view.read(cx).shown.len() == 4));
    let change = |cx: &mut gpui::VisualTestContext, pattern: &'static str| {
        cx.update(|w, cx| {
            view.read(cx)
                .ui
                .include
                .clone()
                .update(cx, |input, cx| input.set_value(pattern, w, cx))
        });
        cx.run_until_parked();
    };
    change(cx, "*.ts");
    assert_eq!(State::load(data.path()).unwrap().include, "");
    change(cx, "[");
    advance_animation(cx, 251);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.filter_error.is_empty());
        assert_eq!(v.shown, vec![0]);
    });
    assert_eq!(State::load(data.path()).unwrap().include, "*.ts");
    change(cx, "*.rs");
    assert!(cx.update(|_, cx| view.read(cx).filter_error.is_empty()));
}

#[gpui::test]
fn refresh_keeps_folded_files_context_and_scroll_and_rejects_stale_jobs(
    cx: &mut gpui::TestAppContext,
) {
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    let reveal = cx.debug_bounds("Reveal 20 lines below").unwrap();
    cx.simulate_click(reveal.center(), Default::default());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.review.files[1].gaps[0].hidden.len(), 100);
            v.toggle_file(0);
            for _ in 0..4 {
                v.expand_gap(1, 0, git::RevealFrom::Above, cx);
            }
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: 40,
                offset_in_item: px(3.),
            });
        })
    });
    cx.run_until_parked();
    let before = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let before = v.scroll.logical_scroll_top();
            v.refresh(cx);
            before
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.collapsed.contains(&0));
            assert_eq!(v.review.files[1].gaps[0].hidden.len(), 20);
            assert_eq!(v.scroll.logical_scroll_top().item_ix, before.item_ix);
            assert_eq!(
                v.scroll.logical_scroll_top().offset_in_item,
                before.offset_in_item
            );
            v.open_picker(w, cx);
            v.ui.quick.update(cx, |i, cx| i.set_value("a.ts", w, cx));
            v.ui.quick
                .update(cx, |i, cx| i.set_value("before.rs", w, cx));
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(&*v.picker.as_ref().unwrap().results, &[1]);
            v.reload("unknown".into(), "main".into(), cx);
            v.reload("main".into(), "main".into(), cx);
            v.reload("feature".into(), "main".into(), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.source, "feature");
        assert!(v.pending.is_none() && v.error.is_empty());
        assert_eq!(v.review.files.len(), 5);
    });
}

#[gpui::test]
fn large_notes_mount_only_nearby_cards(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let pos = Pos {
                file: 0,
                side: Side::Source,
                line: 1,
                byte: 0,
            };
            let mut note = Note::from_range(&v.review, pos, Pos { byte: 3, ..pos }).unwrap();
            note.comment = "Review this code".into();
            v.state.notes = vec![note; 200];
            v.anchors();
            v.open_panel(Page::Notes, w, cx);
        })
    });
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert!(cx.debug_bounds("review-note-0").is_some());
    assert!(cx.debug_bounds("review-note-100").is_none());
    let viewport = cx.debug_bounds("Notes viewport").unwrap();
    let copy = cx.debug_bounds("Copy open notes").unwrap();
    assert_eq!(copy.left() - viewport.left(), px(16.));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-18.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("Copy open notes").unwrap().top(),
        copy.top() - px(18.)
    );
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.note_sizes.len() < 60);
        v.notes_scroll.scroll_to_bottom();
        cx.refresh_windows();
    });
    advance_animation(cx, 32);
    let last = cx.debug_bounds("review-note-199").unwrap();
    assert!((viewport.bottom() - last.bottom() - px(16.)).abs() <= px(1.));
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.notes_scroll.bounds().contains(&last.center()));
        assert!(v.notes_scroll.bounds_for_item(30).is_none());
        assert!(v.note_sizes.len() < 80);
    });
}

#[gpui::test]
fn excluded_syntax_is_deferred_until_shown(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    let excluded = |v: &crate::viewer::Viewer| {
        let id = v
            .review
            .files
            .iter()
            .position(|file| file.name() == "hidden.test.ts")
            .unwrap();
        !v.syntax
            .tokens(id, Side::Source, &v.review.files[id].lines[0])
            .is_empty()
    };
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(!excluded(v));
            v.state.presets[0] = false;
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| excluded(view.read(cx))));
}

#[gpui::test]
fn unified_blame_uses_each_gutters_own_revision_and_number(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.py"), "block:\n    value\nend\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("a.py"), "first\nblock:\n  value\nend\n").unwrap();
    commit(root, "feature");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(false, cx)));
    cx.run_until_parked();
    for (selector, subject) in [
        ("gutter-0-base-2", "base"),
        ("gutter-0-source-3", "feature"),
    ] {
        let gutter = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(gutter.center(), Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).blame.as_ref().unwrap().details.subject,
                subject
            )
        });
    }
}

#[gpui::test]
fn filter_warning_uses_the_panel_width(cx: &mut gpui::TestAppContext) {
    // Use plain text so first-frame language discovery cannot add another
    // warning with the same GPUI selector over the filter panel.
    let repo = super::panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(850.), px(740.)));
    let button = cx.debug_bounds("Filters").unwrap();
    cx.simulate_click(button.center(), Default::default());
    finish_transition(cx, crate::motion::FILTER_DURATION);
    cx.update(|w, cx| {
        let input = view.read(cx).ui.include.clone();
        input.update(cx, |input, cx| input.set_value("[", w, cx));
    });
    cx.run_until_parked();
    for step in [0, -1, -1, 0, 1, 1, 1, 1, 1, 1] {
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(step, w, cx);
                v.state.zoom
            })
        });
        cx.run_until_parked();
        let panel = cx.debug_bounds("Filter options").unwrap();
        let warning = cx.debug_bounds("Filter warning").unwrap();
        let text = cx.debug_bounds("Warning text").unwrap();
        assert!(
            warning.size.width >= panel.size.width - zoom.px(26.),
            "{warning:?} in {panel:?}"
        );
        assert!(
            text.size.width >= warning.size.width - zoom.px(21.)
                && text.right() <= warning.right() + px(1.),
            "{text:?} in {warning:?}"
        );
        assert!(text.size.height <= zoom.px(54.), "{text:?}");
    }
}

#[gpui::test]
fn incoming_tree_is_filtered_interactive_and_survives_install(cx: &mut gpui::TestAppContext) {
    use crate::navigation::Entry;
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    let root = repo.path();
    fs::create_dir(root.join("module")).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    for i in 0..35 {
        fs::write(
            root.join(format!("module/file{i:02}.rs")),
            "fn foo() {}\n".repeat(48),
        )
        .unwrap();
    }
    fs::write(root.join("other/path.rs"), "fn foo() {}\n").unwrap();
    commit(root, "nested files");
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_reviewed(0, cx);
            v.state.show_reviewed = false;
            v.refilter(cx);
            v.comparison_gate = Some(gate);
            v.reload("feature".into(), "main".into(), cx);
            assert!(v.incoming.is_none());
            assert!(!v.rows.is_empty());
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Startup diff").is_some());
    assert!(cx.debug_bounds("folder-module").is_some());
    let file = cx.update(|_, cx| {
        let v = view.read(cx);
        let next = v.incoming.as_ref().unwrap();
        assert!(next.hidden_indentation);
        assert_eq!(next.tree.matching_count, 37);
        assert!(!v.tree_files().contains(&0));
        let Entry::Directory { counts, .. } = &next.tree.rows()[0].entry else {
            panic!()
        };
        assert_eq!((counts.added, counts.removed), (35 * 48, 0));
        v.tree_review()
            .files
            .iter()
            .position(|f| f.name() == "file13.rs")
            .unwrap()
    });
    assert_eq!(file, 17);
    let dir = cx.debug_bounds("folder-module").unwrap();
    cx.simulate_click(dir.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| {
        view.read(cx)
            .incoming
            .as_ref()
            .unwrap()
            .tree
            .visible_row(file)
            .is_none()
    }));
    cx.simulate_click(dir.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.read(cx)
            .tree_scroll()
            .base_handle()
            .set_offset(gpui::point(px(0.), px(-256.)));
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let item = cx.debug_bounds("sidebar-17").unwrap();
    cx.simulate_click(item.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.incoming.as_ref().unwrap().selected, Some(file));
        assert_eq!(v.tree_scroll().offset().y, px(-256.));
    });
    release.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).startup_elapsed().is_none()));
    assert_eq!(cx.debug_bounds("sidebar-17"), Some(item));
    assert!(cx.debug_bounds("file-name-17").is_some());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.incoming.is_none());
        assert_eq!(v.active_file, Some(file));
        assert_eq!(v.tree_scroll().offset().y, px(-256.));
        assert_eq!(v.tree.matching_count, 37);
    });
}

#[gpui::test]
fn failed_and_superseded_comparisons_discard_pending_navigation(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    let start = |cx: &mut gpui::VisualTestContext| {
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.show_whitespace = true;
                v.comparison_gate = Some(gate);
                v.reload("feature".into(), "main".into(), cx);
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("Startup diff").is_some());
        let file = cx.debug_bounds("sidebar-1").unwrap();
        cx.simulate_click(file.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| view.read(cx).incoming.as_ref().unwrap().selected),
            Some(1)
        );
        release
    };
    let release = start(cx);
    cx.update(|w, cx| {
        let input = view.read(cx).ui.include.clone();
        input.update(cx, |s, cx| s.set_value("a.ts", w, cx));
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.tree_files(), &[0]);
        assert!(v.incoming.as_ref().unwrap().selected.is_none());
    });
    drop(release);
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).startup_elapsed().is_none()));
    assert!(cx.debug_bounds("Error icon").is_some());
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.pending.is_none() && v.incoming.is_none());
        assert_eq!(v.review.source, "feature");
        let input = v.ui.include.clone();
        input.update(cx, |s, cx| s.set_value("", w, cx));
    });
    let release = start(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.tree_ready());
            v.toggle_whitespace(cx);
            assert!(!v.tree_ready() && v.tree_files().is_empty());
            assert!(v.startup_elapsed().is_some());
        })
    });
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.hidden_indentation && v.incoming.is_none());
        assert_eq!(v.shown, vec![0, 1]);
        assert_eq!(v.active_file, Some(1));
    });
    let release = start(cx);
    cx.update(|_, cx| view.update(cx, |v, cx| v.reload("main".into(), "main".into(), cx)));
    cx.run_until_parked();
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.source, "main");
        assert!(v.review.files.is_empty() && v.active_file.is_none() && v.incoming.is_none());
        assert!(v.error.is_empty());
    });
}
