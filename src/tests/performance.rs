use super::*;
use crate::viewer::Page;
use gpui::{px, size};

fn sample_review() -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    run(root, &["config", "diff.suppressBlankEmpty", "true"]);
    fs::write(root.join("a.ts"), "first\n\nbefore\n\nlast\n").unwrap();
    // Leave 120 folded lines after the three lines of context around the edit.
    let suffix = "fn example() {}\n".repeat(123);
    fs::write(root.join("before.rs"), &suffix).unwrap();
    fs::write(root.join("script.py"), "if flag:\n    run()\n").unwrap();
    fs::write(root.join("config.yaml"), "values:\n  item: 1\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::rename(root.join("before.rs"), root.join("after.rs")).unwrap();
    fs::write(root.join("after.rs"), format!("fn added() {{}}\n{suffix}")).unwrap();
    fs::write(root.join("a.ts"), "first\n\nafter\n\nlast\n").unwrap();
    fs::write(root.join("script.py"), "if flag:\nrun()\n").unwrap();
    fs::write(root.join("config.yaml"), "values:\nitem: 1\n").unwrap();
    fs::write(root.join("hidden.test.ts"), "export const hidden = 1;\n").unwrap();
    commit(root, "changes");
    repo
}

#[gpui::test]
fn unchanged_rename_opens_the_entire_file_in_both_layouts(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Row;
    let repo = repository();
    let root = repo.path();
    let body = (1..=120).map(|i| format!("line {i}\n")).collect::<String>();
    fs::write(root.join("before.txt"), &body).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::create_dir(root.join("src")).unwrap();
    run(root, &["mv", "before.txt", "src/after.txt"]);
    commit(root, "move and rename");
    let (_data, view, cx) = open_view(&repo, cx);
    let click = |cx: &mut gpui::VisualTestContext, selector| {
        let button = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
    };
    let check_open = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.has_hidden_lines(0));
            assert_eq!(v.diff_text(0), body.trim_end());
            assert_eq!(v.rows.len(), 122);
            for i in 0..120 {
                assert_eq!(v.rows[i + 1], Row::Code(0, Some(i), None));
            }
        });
    };
    for split in [true, false] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).rows, [Row::Header(0)]));
        click(cx, "card-title-0");
        check_open(cx);
        click(cx, "Collapse all");
        click(cx, "Expand all");
        check_open(cx);
        click(cx, "Collapse all");
        cx.update(|_, cx| view.update(cx, |v, cx| v.search("line 75", true, cx)));
        cx.run_until_parked();
        check_open(cx);
        click(cx, "Collapse all");
    }
}

#[gpui::test]
fn refresh_preserves_open_moves_and_exposes_new_edits(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let original = "first\nsecond\nthird\nfourth\nfifth\nsixth\nseventh\neighth\nninth\ntenth\n";
    fs::write(root.join("old.txt"), original).unwrap();
    fs::write(root.join("other.txt"), "other file\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    run(root, &["mv", "other.txt", "z.txt"]);
    commit(root, "first rename");
    let (_data, view, cx) = open_view(&repo, cx);
    let refresh = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
    };
    cx.update(|_, cx| view.update(cx, |v, _| v.toggle_file(0)));
    run(root, &["mv", "old.txt", "new.txt"]);
    commit(root, "second rename");
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.files[0].name(), "new.txt");
        assert_eq!(v.review.files[1].name(), "z.txt");
        assert_eq!(v.collapsed, [0].into());
    });
    fs::write(root.join("new.txt"), format!("  {original}")).unwrap();
    commit(root, "indent first line");
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        let file = &v.review.files[0];
        assert_eq!(file.status, 'R');
        assert_eq!(file.counts(false), (0, 0));
        assert!(!file.whole());
        assert!(v.collapsed.is_empty());
    });
}

#[test]
fn git_preserves_blank_lines_and_cancels_at_publication() {
    let repo = sample_review();
    let request = || git::Comparison {
        mode: git::ComparisonMode::Auto,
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
    for direction in [0, 1] {
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.change_zoom(direction, w, cx);
                v.state.zoom
            })
        });
        cx.run_until_parked();
        let pane = cx.debug_bounds("Diff pane").unwrap();
        let art = cx.debug_bounds("Repository state illustration").unwrap();
        let label = cx
            .debug_bounds("Open a Git repository to start reviewing")
            .unwrap();
        let chooser = cx.debug_bounds("Choose repository").unwrap();
        assert!((art.size.width - zoom.px(130.)).abs() <= px(1.));
        assert!((art.size.height - zoom.px(96.)).abs() <= px(1.));
        assert!((label.top() - art.bottom() - zoom.px(4.)).abs() <= px(1.));
        assert!((label.size.height - zoom.px(20.)).abs() <= px(1.));
        assert!((chooser.top() - label.bottom() - zoom.px(8.)).abs() <= px(1.));
        for item in [art, label, chooser] {
            assert!((item.center().x - pane.center().x).abs() <= px(1.));
        }
        let center_y = (art.top() + chooser.bottom()) / 2.;
        assert!((center_y - pane.center().y).abs() <= px(1.));
    }

    cx.update(|w, cx| view.update(cx, |v, cx| v.toggle_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let placeholder = cx.debug_bounds("No repository selected").unwrap();
    let choose = cx.debug_bounds("Choose").unwrap();
    assert!(placeholder.size.width > px(0.) && placeholder.right() <= choose.left());
    assert!((placeholder.center().y - choose.center().y).abs() <= px(1.));

    let repo = sample_review();
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_checkout(repo.path().into(), cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("card-title-0").is_some());
    assert!(cx.debug_bounds("sidebar-0").is_some());
}

#[gpui::test]
fn filters_preserve_the_last_valid_review_and_reveal_indentation(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let (data, view, cx) = open_view(&repo, cx);
    assert!(cx.update(|_, cx| view.read(cx).hidden_indentation));
    cx.simulate_resize(size(px(850.), px(540.)));
    advance_animation(cx, 12_000);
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
            let toast = cx.debug_bounds("Indentation toast").unwrap();
            let action = cx.debug_bounds("Show whitespace").unwrap();
            assert!(toast.contains(&action.center()) && action.bottom() <= px(540.));
            assert!(action.right() <= toast.right() + px(1.));
        }
    }
    let button = cx.debug_bounds("Show whitespace").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    assert!(State::load(data.path()).unwrap().show_whitespace);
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
        assert_eq!(v.header_counts().unwrap().filtered.files, 1);
    });
    assert_eq!(State::load(data.path()).unwrap().include, "*.ts");
    change(cx, "*.rs");
    assert!(cx.update(|_, cx| view.read(cx).filter_error.is_empty()));
}

#[gpui::test]
fn indentation_toast_tracks_the_affected_comparison(cx: &mut gpui::TestAppContext) {
    use crate::viewer::ToastKind::{Filter, Indentation};

    let repo = sample_review();
    run(repo.path(), &["branch", "other"]);
    let (_data, view, cx) = open_view(&repo, cx);
    // GPUI retains old debug bounds, so check the frames supplied to the stack.
    let visible = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.review_toasts(cx)
                    .into_iter()
                    .map(|f| f.kind)
                    .collect::<Vec<_>>()
            })
        })
    };
    let switch = |cx: &mut gpui::VisualTestContext, files| {
        cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(files, w, cx)));
        advance_animation(cx, WORKSPACE_MS + 300);
    };
    let dismiss = |cx: &mut gpui::VisualTestContext, selector| {
        let toast = cx.debug_bounds("Indentation toast").unwrap();
        let close = cx.debug_bounds(selector).unwrap();
        assert!(toast.contains(&close.center()));
        cx.simulate_click(close.center(), Default::default());
        advance_animation(cx, 300);
        assert!(visible(cx).is_empty());
        assert!(cx.update(|_, cx| !view.read(cx).state.show_whitespace));
    };
    advance_animation(cx, 12_000);
    assert_eq!(visible(cx), [Indentation]);
    switch(cx, true);
    assert!(visible(cx).is_empty());
    switch(cx, false);
    assert_eq!(visible(cx), [Indentation]);
    dismiss(cx, "Dismiss toast 1");
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    switch(cx, true);
    switch(cx, false);
    assert!(visible(cx).is_empty());

    cx.update(|_, cx| view.update(cx, |v, cx| v.reload("other".into(), "main".into(), cx)));
    cx.run_until_parked();
    advance_animation(cx, 300);
    dismiss(cx, "Dismiss toast 2");
    for pattern in ["*.ts", "", "["] {
        cx.update(|w, cx| {
            let input = view.read(cx).ui.include.clone();
            input.update(cx, |s, cx| s.set_value(pattern, w, cx));
        });
        cx.run_until_parked();
        advance_animation(cx, 300);
        assert_eq!(visible(cx).contains(&Indentation), pattern != "*.ts");
    }
    assert_eq!(visible(cx), [Indentation, Filter]);
    let action = cx.debug_bounds("Show whitespace").unwrap();
    cx.simulate_click(action.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(visible(cx), [Filter]);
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
    cx.update(|_, cx| view.update(cx, |v, cx| v.delete_note(199, cx)));
    advance_animation(cx, 60);
    let exit = cx.debug_bounds("exiting-open-slot-0").unwrap();
    assert!(exit.size.height > px(0.) && exit.size.height < last.size.height);
    advance_animation(cx, 240);
    let new_last = cx.debug_bounds("review-note-198").unwrap();
    assert!((viewport.bottom() - new_last.bottom() - px(16.)).abs() <= px(1.));
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.note_exits.is_empty());
        assert!(v.notes_scroll.offset().y < px(0.));
        assert!(v.note_sizes.len() < 80);
        assert!(!v.note_sizes.contains_key(&(199, false)));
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
fn line_number_gutters_fit_the_larger_revision_in_every_view(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let middle = "context\n".repeat(99_998);
    fs::write(root.join("large.txt"), format!("{middle}old")).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    fs::write(root.join("large.txt"), format!("first\n{middle}new")).unwrap();
    fs::write(root.join("small.txt"), "short").unwrap();
    commit(root, "cross the six-digit boundary");
    let (_data, view, cx) = open_view(&repo, cx);
    let gutter =
        |cx: &mut gpui::VisualTestContext, selector| cx.debug_bounds(selector).unwrap().size;
    for split in [false, true] {
        cx.update(|_, cx| view.update(cx, |v, cx| v.switch_layout(split, cx)));
        cx.run_until_parked();
        let first = gutter(cx, "gutter-0-source-1");
        assert!(first.width > px(34.));
        assert_eq!(gutter(cx, "gutter-0-source-100000"), first);
        assert_eq!(gutter(cx, "gutter-0-base-99999"), first);
        assert_eq!(gutter(cx, "gutter-1-source-1").width, px(34.));
    }
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.select_font("JetBrains Mono", cx);
            v.change_zoom(1, w, cx);
            v.expand_gap(0, 0, git::RevealFrom::Above, cx);
        })
    });
    cx.run_until_parked();
    let expanded = gutter(cx, "gutter-0-source-10");
    // Six 6 dp digits in JetBrains Mono and 4 dp of padding at 110% zoom.
    assert_eq!(expanded.width, px(44.));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.workspace = false;
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("large.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(gutter(cx, "gutter-0-source-1"), expanded);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.document_scroll().scroll_to(gpui::ListOffset {
                item_ix: 99_999,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(gutter(cx, "gutter-0-source-100000"), expanded);
    if let Some(saved) = cx.update(|_, cx| view.update(cx, |v, _| v.flush_workspace())) {
        saved.recv_blocking().unwrap().unwrap();
    }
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
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    let toggle = |cx: &mut gpui::VisualTestContext| {
        let button = cx.debug_bounds("Filters").unwrap();
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        advance_animation(cx, 300);
    };
    toggle(cx);
    advance_animation(cx, 9000);
    assert!(cx.debug_bounds("Filter toast").is_some());
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids().len()), 1);
    let close = cx.debug_bounds("Dismiss toast 1").unwrap();
    cx.simulate_click(close.center(), Default::default());
    cx.run_until_parked();
    advance_animation(cx, 300);
    advance_animation(cx, 300);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
    toggle(cx);
    assert!(cx.debug_bounds("Filter warning").is_some());
    toggle(cx);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), [2]);
    toggle(cx);
    assert!(cx.update(|_, cx| view.read(cx).toasts.ids().is_empty()));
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
        assert_eq!(v.header_counts().unwrap().filtered.files, 37);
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
        assert_eq!(v.header_counts().unwrap().filtered.files, 37);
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
    run(repo.path(), &["branch", "unchanged", "main"]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.reload("main".into(), "unchanged".into(), cx)));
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

fn large_branch_list(v: &mut crate::viewer::Viewer) {
    v.review.refs = (0..10_000)
        .map(|i| {
            let name = if i == 9500 {
                v.review.source.clone()
            } else {
                format!("branch-{i}")
            };
            git::Branch {
                full: format!("refs/heads/{name}"),
                name,
                tip: v.review.head.clone(),
                remote: false,
                fetch: None,
            }
        })
        .collect();
}

#[gpui::test]
fn large_branch_picker_reveals_only_the_current_page_and_restores_it_after_search(
    cx: &mut gpui::TestAppContext,
) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = sample_review();
    let (_data, view, cx) = open_view(&repo, cx);
    let field = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            large_branch_list(v);
            v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
            v.ui.branches.clone()
        })
    });
    cx.run_until_parked();
    advance_animation(cx, 250);
    let selected = cx.debug_bounds("ref-9500").unwrap();
    let viewport = cx.debug_bounds("Picker viewport").unwrap();
    assert!((selected.center().y - viewport.center().y).abs() <= px(1.));
    assert!(cx.debug_bounds("ref-0").is_none());
    assert!(cx.debug_bounds("ref-9400").is_none());
    assert!(cx.debug_bounds("ref-9600").is_none());
    for query in ["branch-1234", ""] {
        cx.update(|w, cx| field.update(cx, |s, cx| s.set_value(query, w, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let picker = view.read(cx).picker.as_ref().unwrap();
            assert_eq!(picker.selected, if query.is_empty() { 9500 } else { 0 });
        });
    }
}

#[gpui::test]
#[ignore = "local navigation timing fixture"]
fn navigation_timings(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    use std::time::Instant;
    let repo = sample_review();
    let body = (0..20_000)
        .map(|i| format!("body line {i}\n"))
        .collect::<String>();
    fs::write(repo.path().join("large.txt"), &body).unwrap();
    commit(repo.path(), "large file");
    let (_data, view, cx) = open_view(&repo, cx);
    let mut times = vec![];
    for n in 0..5 {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let file = v
                    .review
                    .files
                    .iter()
                    .position(|f| f.name() == "large.txt")
                    .unwrap();
                v.jump(file, Some(15_000), cx);
            })
        });
        cx.run_until_parked();
        fs::write(
            repo.path().join("large.txt"),
            format!("{}{}", "extra\n".repeat(n + 1), body),
        )
        .unwrap();
        commit(repo.path(), "new lines");
        let t = Instant::now();
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).error.is_empty()));
        times.push(t.elapsed());
    }
    times.sort();
    eprintln!("refresh 20k lines median {:?}", times[2]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            large_branch_list(v);
            v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.picker.as_ref().unwrap().results.len() >= 10_000);
            v.dismiss_picker(w, cx);
            let mut times = Vec::new();
            for _ in 0..101 {
                let t = Instant::now();
                v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
                times.push(t.elapsed());
                v.dismiss_picker(w, cx);
            }
            times.sort();
            eprintln!("cached branch picker 10k rows setup median {:?}", times[50]);
        })
    });
}

fn numbered_body() -> String {
    (0..300)
        .map(|i| format!("line {i} {}\n", "α水 ".repeat(45)))
        .collect()
}

fn refresh_position(v: &crate::viewer::Viewer) -> (String, String, gpui::Pixels) {
    let top = v.scroll.logical_scroll_top();
    let crate::viewer::Row::Code(file, a, b) = v.rows[top.item_ix] else {
        panic!("Expected a code row, got {:?}", v.rows[top.item_ix])
    };
    let file = &v.review.files[file];
    (
        file.name().to_string(),
        file.lines[b.or(a).unwrap()].text.to_string(),
        top.offset_in_item,
    )
}

#[gpui::test]
fn refresh_follows_wrapped_code_and_renames_in_both_layouts(cx: &mut gpui::TestAppContext) {
    let repo = sample_review();
    let root = repo.path();
    let body = numbered_body();
    fs::write(root.join("middle.txt"), &body).unwrap();
    fs::write(root.join("next.txt"), "next\n".repeat(160)).unwrap();
    commit(root, "long body");
    let (_data, view, cx) = open_view(&repo, cx);
    let refresh = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| assert!(view.read(cx).error.is_empty()));
    };
    for (split, count) in [(true, 110), (false, 3)] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.switch_layout(split, cx);
                if split {
                    v.toggle_file(0);
                    v.expand_gap(1, 0, git::RevealFrom::Above, cx);
                }
                let row = v
                    .rows
                    .iter()
                    .position(|r| {
                        let crate::viewer::Row::Code(f, a, b) = *r else {
                            return false;
                        };
                        let file = &v.review.files[f];
                        file.name() == "middle.txt"
                            && file.lines[b.or(a).unwrap()].text.starts_with("line 121 ")
                    })
                    .unwrap();
                v.scroll.scroll_to(gpui::ListOffset {
                    item_ix: row,
                    offset_in_item: px(4.5),
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
        let before = cx.update(|_, cx| refresh_position(view.read(cx)));
        fs::write(
            root.join("middle.txt"),
            format!("{}{}", "added\n".repeat(count), body),
        )
        .unwrap();
        fs::write(root.join("0-new.txt"), "earlier in the list\n".repeat(100)).unwrap();
        commit(root, "edit above");
        refresh(cx);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(refresh_position(v), before);
            assert_eq!(v.review.files[v.active_file.unwrap()].name(), "middle.txt");
            assert!(v.collapsed.contains(&1));
            assert_eq!(v.review.files[2].gaps[0].hidden.len(), 100);
        });
    }
    let before = cx.update(|_, cx| refresh_position(view.read(cx)));
    fs::rename(root.join("middle.txt"), root.join("moved.txt")).unwrap();
    commit(root, "rename file");
    refresh(cx);
    assert_eq!(
        cx.update(|_, cx| refresh_position(view.read(cx))),
        ("moved.txt".into(), before.1, before.2)
    );
    fs::remove_file(root.join("moved.txt")).unwrap();
    commit(root, "remove file");
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.files[v.active_file.unwrap()].name(), "next.txt");
    });
}

#[gpui::test]
fn refresh_prefers_an_incoming_selection(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(6);
    let (_data, view, cx) = open_view(&repo, cx);
    fs::write(repo.path().join("earlier.txt"), "abc").unwrap();
    commit(repo.path(), "reorder files");
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.jump(2, None, cx);
            v.comparison_gate = Some(gate);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.incoming.is_some());
            v.select_tree_file(4, crate::viewer::SelectionOrigin::TreeClick, cx);
        })
    });
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.active_file, Some(4));
        assert_eq!(
            v.rows[v.scroll.logical_scroll_top().item_ix],
            crate::viewer::Row::Header(4)
        );
    });
}

#[gpui::test]
fn file_refresh_relocates_text_and_keeps_inactive_tabs(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let body = numbered_body();
    let root = repo.path();
    fs::write(root.join("file01.txt"), &body).unwrap();
    commit(root, "number rows");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let open = |cx: &mut gpui::VisualTestContext, path: &str| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(Path::new(path), OpenMode::Permanent, cx)
            })
        });
        cx.run_until_parked();
    };
    open(cx, "file01.txt");
    cx.update(|_, cx| {
        view.read(cx).document_scroll().scroll_to(gpui::ListOffset {
            item_ix: 145,
            offset_in_item: px(2.5),
        })
    });
    open(cx, "file02.txt");
    fs::write(
        root.join("file01.txt"),
        format!("{}{}", "earlier\n".repeat(90), body),
    )
    .unwrap();
    commit(root, "lines above");
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).files.active), Some(1));
    open(cx, "file01.txt");
    cx.update(|_, cx| {
        let v = view.read(cx);
        let top = v.document_scroll().logical_scroll_top();
        assert_eq!(top.item_ix, 235);
        assert_eq!(top.offset_in_item, px(2.5));
        assert!(
            v.files.text().unwrap().lines[top.item_ix]
                .text
                .starts_with("line 145 ")
        );
    });
    fs::rename(root.join("file01.txt"), root.join("moved.txt")).unwrap();
    commit(root, "rename active tab");
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tab().unwrap().path, Path::new("moved.txt"));
        assert_eq!(v.files.tab_for_path(Path::new("moved.txt")), Some(0));
        assert_eq!(v.document_scroll().logical_scroll_top().item_ix, 235);
    });
}

#[gpui::test]
fn folded_dense_hunks_settle_with_both_revisions_highlighted(cx: &mut gpui::TestAppContext) {
    // Each change straddles two pages on both sides. The 16 full pages
    // exceed the token budget, but their visible rows fit comfortably.
    let repo = repository();
    let path = repo.path().join("dense.json");
    let changes = [96, 288, 480, 672];
    let document = |value| {
        let mut text = String::from("[\n");
        let prefix = "0,".repeat(130);
        for row in 1..768 {
            let n = if changes.contains(&row) { value } else { 0 };
            text.push_str(&format!("[{prefix}{row},{n}],\n"));
        }
        text.push_str("[]]\n");
        text
    };
    fs::write(&path, document(1)).unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "feature"]);
    fs::write(&path, document(2)).unwrap();
    commit(repo.path(), "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(5200.), px(1600.)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        for side in [Side::Base, Side::Source] {
            for n in changes.into_iter().flat_map(|row| [row, row + 1]) {
                let line = v.review.files[0]
                    .lines
                    .iter()
                    .find(|l| side.number(l) == Some(n))
                    .unwrap();
                assert!(!v.syntax.tokens(0, side, line).is_empty(), "{side:?} {n}");
            }
        }
    });
}

#[gpui::test]
fn large_diff_highlights_both_revisions_at_the_changed_hunk(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let path = repo.path().join("source.ts");
    let prefix = "export const line = 0;\n".repeat(4000);
    fs::write(&path, format!("{prefix}const result = 1;\n")).unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "feature"]);
    fs::write(&path, format!("{prefix}const result = 2;\n")).unwrap();
    commit(repo.path(), "changed");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        for side in [Side::Base, Side::Source] {
            let line = v.review.files[0]
                .lines
                .iter()
                .find(|l| side.number(l) == Some(4001))
                .unwrap();
            let spans = v.syntax.tokens(0, side, line);
            assert!(
                spans
                    .iter()
                    .any(|(_, id)| crate::syntax::grammar::name(*id) == "number"),
                "{side:?}"
            );
        }
    });
}
