use super::*;
use crate::{image_preview::Previews, viewer::Row};
use gpui::{px, size};

fn sample(color: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200"><circle cx="50" cy="50" r="45" fill="{color}"/></svg>"#
    )
}

fn setup() -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.svg"), sample("red")).unwrap();
    fs::write(root.join("deleted.svg"), r#"<svg width="120" height="50" xmlns="http://www.w3.org/2000/svg"><rect width="60" height="25" fill="lime"/></svg>"#).unwrap();
    fs::write(root.join("old.svg"), sample("navy")).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::rename(root.join("old.svg"), root.join("renamed.svg")).unwrap();
    fs::write(root.join("a.svg"), sample("blue")).unwrap();
    fs::write(root.join("b.SVG"), sample("yellow")).unwrap();
    fs::write(root.join("invalid.svg"), "<svg").unwrap();
    fs::remove_file(root.join("deleted.svg")).unwrap();
    commit(root, "source");
    fs::write(root.join("a.svg"), "local edit").unwrap();
    repo
}

#[test]
fn preview_sides_follow_git_blobs_and_modes_belong_to_one_review() {
    let repo = setup();
    let review = git::compare(repo.path(), "topic", "main").unwrap();
    let mut previews = Previews::default();
    previews.reset(&Default::default(), &review);
    let pair = |name: &str| {
        previews
            .pair(review.files.iter().position(|f| f.name() == name).unwrap())
            .unwrap()
    };
    assert!(pair("b.SVG").target.is_none());
    assert!(pair("deleted.svg").source.is_none());
    assert_eq!(pair("renamed.svg").target, pair("renamed.svg").source);
    assert_ne!(pair("a.svg").target, pair("a.svg").source);
    for (kind, color) in [(Kind::Delete, "red"), (Kind::Add, "blue")] {
        let line = review.files[0]
            .lines
            .iter()
            .find(|l| l.kind == kind)
            .unwrap();
        assert_eq!(line.text, sample(color));
        assert!(line.tokens.iter().any(|(range, token)| {
            crate::syntax::grammar::name(*token) == "string" && &line.text[range.clone()] == color
        }));
    }
    assert!(previews.show_text(0));
    previews.reset(&review, &review);
    assert!(!previews.showing(0) && previews.showing(1));
    let mut next = git::compare(repo.path(), "topic", "main").unwrap();
    next.head = "updated".into();
    previews.reset(&review, &next);
    assert!(previews.showing(0));
}

fn click(cx: &mut gpui::VisualTestContext, id: &'static str) {
    let pos = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"))
        .center();
    cx.simulate_click(pos, Default::default());
    cx.run_until_parked();
}

#[gpui::test]
fn comparison_height_tracks_the_fitted_width(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let path = repo.path().join("banner.svg");
    fs::write(&path, sample("red").replace("100 200", "100 30")).unwrap();
    commit(repo.path(), "small original");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(&path, sample("blue").replace("100 200", "2000 500")).unwrap();
    commit(repo.path(), "wide replacement");
    let (_data, _view, cx) = open_view(&repo, cx);
    for width in [1220., 880., 2480.] {
        cx.simulate_resize(size(px(width), px(760.)));
        cx.run_until_parked();
        let target = cx.debug_bounds("svg-Target-0").unwrap();
        let source = cx.debug_bounds("svg-Source-0").unwrap();
        assert_eq!(target.top(), source.top());
        assert_eq!(target.size.height, source.size.height);
        let original = (target.size.width * 0.30).min(px(196.));
        let replacement = (source.size.width / 4.).min(px(240.));
        let expected = original.max(replacement);
        assert!(
            (source.size.height - expected).abs() <= px(1.),
            "{source:?} at {width}"
        );
    }
}

#[gpui::test]
fn svg_cards_toggle_individually_and_find_reveals_text(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    let target = cx.debug_bounds("svg-Target-0").unwrap();
    let source = cx.debug_bounds("svg-Source-0").unwrap();
    assert!(target.right() < source.left());
    assert_eq!(target.size.height, px(200.));
    assert_eq!(target.size.height, source.size.height);
    assert!(cx.debug_bounds("svg-Target-1").is_none());
    let ids = cx.update(|_, cx| view.read(cx).previews.cached_ids());
    assert!(ids.len() >= 3);
    click(cx, "Settings");
    for _ in 0..3 {
        finish_transition(cx, crate::motion::PANEL_DURATION / 3);
        let current = cx.update(|_, cx| view.read(cx).previews.cached_ids());
        assert_eq!(ids.len(), current.len());
        assert!(ids.iter().all(|id| current.contains(id)));
        assert!(cx.debug_bounds("svg-Source-0").is_some());
    }
    cx.dispatch_action(crate::viewer::DismissPanel);
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let button = cx.debug_bounds("svg-Text-0").unwrap();
    let check = cx.debug_bounds("review-file-0").unwrap();
    let open = cx.debug_bounds("open-file-0").unwrap();
    assert!(check.right() <= button.left() && button.right() <= open.left());
    assert_eq!(button.size, open.size);
    assert!(cx.debug_bounds("svg-Preview-0").is_none());
    click(cx, "svg-Text-0");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.previews.showing(0), "rows after click {:?}", v.rows);
        assert!(!v.rows.contains(&Row::Image(0)));
    });
    assert!(cx.debug_bounds("svg-Source-1").is_some());
    click(cx, "svg-Preview-0");
    cx.update(|_, cx| {
        let current = view.read(cx).previews.cached_ids();
        assert!(ids.iter().all(|id| current.contains(id)));
    });
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_layout(false, cx);
            v.change_zoom(1, w, cx);
        })
    });
    cx.simulate_resize(size(px(920.), px(700.)));
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("svg-Source-0").unwrap().size.height,
        px(200.)
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.search("blue", true, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.rows.iter().any(|row| matches!(row, Row::Code(0, ..))));
            assert!(v.rows.contains(&Row::Image(1)));
            let invalid = v
                .review
                .files
                .iter()
                .position(|f| f.name() == "invalid.svg")
                .unwrap();
            v.jump(invalid, None, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        let invalid = v
            .review
            .files
            .iter()
            .position(|f| f.name() == "invalid.svg")
            .unwrap();
        assert!(
            v.rows
                .iter()
                .any(|row| matches!(row,Row::Code(i,..) if *i==invalid))
        );
    });
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let line = v.review.files[1]
                .lines
                .iter()
                .position(|l| l.new == Some(1))
                .unwrap();
            let start = Pos {
                file: 1,
                line,
                side: Side::Source,
                byte: 0,
            };
            let mut note = Note::from_range(&v.review, start, Pos { byte: 4, ..start }).unwrap();
            note.comment = "Check the SVG".into();
            v.state.notes.push(note);
            v.anchors();
            assert!(v.previews.showing(1));
            v.go_to_note(0, w, cx);
            assert!(!v.previews.showing(1));
            assert!(v.rows.contains(&Row::Note(1, 0)));
            v.edit_note(0, true, w, cx);
            v.set_svg_mode(1, true, cx);
            assert!(!v.previews.showing(1));
            assert!(v.rows.contains(&Row::Draft(1)));
        })
    });
}

#[gpui::test]
fn svg_toggle_preserves_a_whole_file_note_draft(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "add-file-note-0");
    cx.simulate_input("Check the colors");
    for (button, preview) in [("svg-Text-0", false), ("svg-Preview-0", true)] {
        click(cx, button);
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.previews.showing(0), preview);
            assert_eq!(v.rows.contains(&Row::Image(0)), preview);
            assert_eq!(v.rows[1], Row::Draft(0));
            assert_eq!(v.ui.note.read(cx).value().as_str(), "Check the colors");
        });
    }
}

#[gpui::test]
fn svg_files_toggle_preserves_git_source_and_per_tab_selection(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(true, w, cx)));
    cx.run_until_parked();
    let open = |cx: &mut gpui::VisualTestContext, path: &str| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(Path::new(path), OpenMode::Permanent, cx)
            })
        });
        cx.run_until_parked();
    };
    open(cx, "a.svg");
    let preview = cx.debug_bounds("File image").unwrap();
    assert!(preview.size.height > px(240.) && preview.size.width > px(200.));
    assert!(
        cx.debug_bounds("Show SVG text").unwrap().right()
            <= cx.debug_bounds("Open source file").unwrap().left()
    );
    let before = cx.update(|_, cx| view.read(cx).toasts.ids());
    click(cx, "Show SVG text");
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), before);
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            let file = v.files.text().unwrap();
            assert_eq!(file.lines[0].text, sample("blue"));
            let names = v
                .files
                .tokens(0)
                .iter()
                .map(|(_, i)| crate::syntax::grammar::name(*i))
                .collect::<Vec<_>>();
            for token in ["tag", "attribute", "string", "punctuation"] {
                assert!(names.contains(&token), "{names:?}");
            }
            let start = Pos {
                file: 0,
                line: 0,
                side: Side::Source,
                byte: 1,
            };
            v.selection = Some((start, Pos { byte: 4, ..start }));
            assert_eq!(v.selected_code().as_deref(), Some("svg"));
        })
    });
    advance_animation(cx, WORKSPACE_MS);
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.files.enabled && v.files.tabs.is_empty() && v.focus.is_focused(w)
    }));
    cx.simulate_keystrokes("cmd-shift-t");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.tab().unwrap().show_text);
        assert_eq!(v.selected_code().as_deref(), Some("svg"));
    });
    click(cx, "Show SVG preview");
    assert!(cx.update(|_, cx| view.read(cx).selected_code().is_none()));
    open(cx, "b.SVG");
    assert!(cx.debug_bounds("File image").is_some());
    click(cx, "Show SVG text");
    open(cx, "a.svg");
    assert!(cx.debug_bounds("File image").is_some());
    click(cx, "Show SVG text");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).selected_code()).as_deref(),
        Some("svg")
    );
    click(cx, "Show SVG preview");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.file_frames = Some(Vec::new());
            v.search("blue", true, cx)
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.hits.len(), 1, "error={:?}", v.search_error);
        assert!(v.files.tab().unwrap().show_text);
        // GPUI's test window retains old debug bounds. Check the last painted
        // document and the current tab instead of a stale image rectangle.
        assert!(v.files.tab().unwrap().preview().is_none());
        let (tab, _) = v
            .file_frames
            .as_ref()
            .unwrap()
            .last()
            .copied()
            .flatten()
            .unwrap();
        assert_eq!(v.files.tab().unwrap().id, tab);
    });
    assert!(cx.update(|_, cx| view.read(cx).previews.showing(0)));
    open(cx, "b.SVG");
    assert!(cx.debug_bounds("Show SVG preview").is_some());
    open(cx, "invalid.svg");
    assert!(cx.update(|_, cx| view.read(cx).files.text().is_some()));
}

fn animated_gif(color: u8) -> Vec<u8> {
    let mut data = Vec::new();
    let mut writer = image::codecs::gif::GifEncoder::new(&mut data);
    for value in [color, 255 - color] {
        let frame = image::RgbaImage::from_pixel(10, 20, image::Rgba([value, 10, 0, 255]));
        writer
            .encode_frame(image::Frame::from_parts(
                frame,
                0,
                0,
                image::Delay::from_numer_denom_ms(80, 1),
            ))
            .unwrap();
    }
    drop(writer);
    data
}

#[gpui::test]
fn raster_comparison_playback_and_file_cache(cx: &mut gpui::TestAppContext) {
    use crate::image_preview::Location;
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.GIF"), animated_gif(100)).unwrap();
    commit(root, "add animation");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("a.GIF"), animated_gif(200)).unwrap();
    commit(root, "change animation");
    fs::write(root.join("a.GIF"), b"uncommitted").unwrap();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    let target = cx.debug_bounds("image-Target-0").unwrap();
    let source = cx.debug_bounds("image-Source-0").unwrap();
    assert!(target.right() < source.left());
    assert_eq!(target.size.height, px(20.));
    assert!(cx.debug_bounds("svg-Text-0").is_none());
    let ids = cx.update(|_, cx| view.read(cx).previews.cached_ids());
    assert_eq!(ids.len(), 2);
    let running = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).previews.running(Location::Diff(0)))
    };
    assert!(running(cx));
    click(cx, "Pause animation");
    assert!(!running(cx));
    let paused = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let previews = &view.read(cx).previews;
            previews.playback(Location::Diff(0), previews.pair(0).unwrap())
        })
    };
    assert_eq!(paused(cx), Some(true));
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(true, w, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("a.GIF"), OpenMode::Permanent, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("File image").is_some());
    assert!(cx.debug_bounds("Pause animation").is_some());
    assert!(cx.debug_bounds("Show SVG text").is_none());
    let current = cx.update(|_, cx| view.read(cx).previews.cached_ids());
    assert_eq!(current.len(), 2);
    assert!(ids.iter().all(|id| current.contains(id)));
    advance_animation(cx, WORKSPACE_MS);
    let tab = cx.update(|_, cx| view.read(cx).files.tab().unwrap().id);
    assert!(cx.update(|_, cx| view.read(cx).previews.running(Location::Tab(tab))));
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(false, w, cx)));
    advance_animation(cx, 25);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.workspace.has_outgoing());
        assert!(!v.previews.running(Location::Tab(tab)));
        assert_eq!(v.previews.cached_ids().len(), 2);
    });
    advance_animation(cx, WORKSPACE_MS - 25);
    assert_eq!(paused(cx), Some(true));
    click(cx, "Play animation");
    assert_eq!(paused(cx), Some(false));
    assert!(running(cx));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_file(0);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(!running(cx));
}

#[gpui::test]
fn toolbar_icons_follow_the_fold_state_and_sidebar_shortcut(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let moving = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            let now = cx.background_executor().now();
            (v.fold_icon.moving_at(now), v.sidebar_icon.moving_at(now))
        })
    };
    assert_eq!(moving(cx), (false, false));
    click(cx, "Collapse all");
    assert_eq!(moving(cx), (true, false));
    advance_animation(cx, 75);
    cx.simulate_keystrokes("cmd-b");
    cx.run_until_parked();
    assert_eq!(moving(cx), (true, true));
    advance_animation(cx, 75);
    assert_eq!(moving(cx), (false, true));
    advance_animation(cx, 75);
    assert_eq!(moving(cx), (false, false));
    click(cx, "Expand all");
    assert_eq!(moving(cx), (true, false));
    cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.side = false));
    cx.simulate_keystrokes("cmd-b");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).sidebar_slide.is_open()));
    assert_eq!(moving(cx), (true, false));
}

#[gpui::test]
fn review_check_is_transient_and_cancels_on_uncheck(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    for (keys, factor) in [("cmd-- cmd--", 0.75), ("cmd-0", 1.), ("cmd-= cmd-=", 1.25)] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        for checked in [true, false] {
            let target = cx.debug_bounds("review-file-0").unwrap();
            let square = cx.debug_bounds("review-box-0").unwrap();
            assert_eq!(target.size, size(px(32. * factor), px(32. * factor)));
            assert_eq!(square.size, size(px(16. * factor), px(16. * factor)));
            assert_eq!(target.center(), square.center());
            click(cx, "review-file-0");
            cx.update(|_, cx| {
                let v = view.read(cx);
                assert_eq!(v.reviewed.contains(&0), checked);
                assert_eq!(v.check_started.contains_key(&0), checked);
                assert!(!v.collapsed.contains(&0));
            });
        }
    }
    click(cx, "review-file-0");
    cx.executor().advance_clock(crate::motion::CHECK_DURATION);
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.check_started.is_empty());
        assert!(v.reviewed.contains(&0));
    });
}

#[gpui::test]
fn raster_one_bad_side_keeps_the_other_and_links_are_not_followed(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let png = |path: &str, red| {
        image::RgbaImage::from_pixel(3, 1, image::Rgba([red, 10, 20, 128]))
            .save_with_format(root.join(path), image::ImageFormat::Png)
            .unwrap();
    };
    png("a.png", 40);
    png("deleted.PNG", 50);
    png("old.png", 60);
    commit(root, "originals");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("a.png"), b"\x89PNG\r\n\x1a\n\0broken").unwrap();
    png("added.png", 70);
    fs::rename(root.join("old.png"), root.join("moved.PnG")).unwrap();
    fs::remove_file(root.join("deleted.PNG")).unwrap();
    std::os::unix::fs::symlink("added.png", root.join("link.png")).unwrap();
    commit(root, "changes");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        let index = |name: &str| {
            v.review
                .files
                .iter()
                .position(|f| f.name() == name)
                .unwrap()
        };
        let pair = |name: &str| v.previews.pair(index(name)).unwrap();
        let broken = pair("a.png");
        assert!(v.previews.failed(broken.source.unwrap()));
        assert!(!v.previews.failed(broken.target.unwrap()));
        assert!(v.rows.contains(&Row::Image(index("a.png"))));
        assert!(pair("deleted.PNG").source.is_none());
        assert!(pair("added.png").target.is_none());
        assert_eq!(pair("moved.PnG").target, pair("moved.PnG").source);
        assert!(v.previews.pair(index("link.png")).is_none());
    });
    let entries = crate::snapshot::entries(root, "HEAD").unwrap();
    assert!(
        entries
            .iter()
            .find(|e| e.name() == "link.png")
            .unwrap()
            .image()
            .is_none()
    );
}

#[gpui::test]
fn svg_preview_retains_the_original_scroll_offset(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let path = repo.path().join("scroll.svg");
    fs::write(&path, sample("red")).unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    let lines = "<!-- source comment -->\n".repeat(200);
    fs::write(
        &path,
        sample("blue").replace("</svg>", &format!("\n{lines}</svg>")),
    )
    .unwrap();
    commit(repo.path(), "source");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.switch_view(true, w, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("scroll.svg"), OpenMode::Permanent, cx)
        })
    });
    cx.run_until_parked();
    click(cx, "Show SVG text");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(
                v.files
                    .tokens(90)
                    .iter()
                    .any(|(_, i)| crate::syntax::grammar::name(*i) == "comment")
            );
            v.document_scroll().scroll_to(gpui::ListOffset {
                item_ix: 90,
                offset_in_item: px(3.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let top = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.read(cx).document_scroll().logical_scroll_top())
    };
    let before = top(cx);
    assert_eq!(before.item_ix, 90);
    click(cx, "Show SVG preview");
    assert!(cx.update(|_, cx| view.read(cx).files.text().is_none()));
    click(cx, "Show SVG text");
    assert_eq!(before.item_ix, top(cx).item_ix);
    assert_eq!(before.offset_in_item, top(cx).offset_in_item);
}

#[gpui::test]
fn obsolete_svg_text_cannot_start_a_selection_in_preview(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("a.svg"), OpenMode::Permanent, cx);
        })
    });
    advance_animation(cx, WORKSPACE_MS);
    click(cx, "Show SVG text");
    let at = cx.debug_bounds("code-0-0-source").unwrap().center();
    stale::before_event::<gpui::MouseDownEvent>(&view, cx, |v, _, cx| {
        v.set_file_svg_text(false, cx)
    });
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.tab().unwrap().preview().is_some());
        assert!(v.selection.is_none() && v.selection_drag.is_none() && v.blame.is_none());
    });
}

#[gpui::test]
fn diff_svg_toggle_keeps_its_keyboard_focus(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "svg-Text-0");
    assert!(!cx.update(|_, cx| view.read(cx).previews.showing(0)));
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
    assert!(
        cx.update(|_, cx| view.read(cx).previews.showing(0)),
        "Enter failed to toggle SVG back"
    );
}

#[gpui::test]
fn diff_svg_toggle_keeps_review_shortcuts_active(cx: &mut gpui::TestAppContext) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "svg-Text-0");
    cx.simulate_keystrokes("cmd-d");
    assert!(
        cx.update(|_, cx| view.read(cx).files.enabled),
        "cmd-d did not switch to files"
    );
}

#[gpui::test]
fn hiding_a_focused_header_restores_viewer_focus_and_preserves_find_focus(
    cx: &mut gpui::TestAppContext,
) {
    let repo = setup();
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "svg-Text-0");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "a.svg".into();
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|w, cx| view.read(cx).focus.is_focused(w)));
    cx.simulate_keystrokes("cmd-f");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude.clear();
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|w, cx| {
        view.read(cx)
            .ui
            .find
            .read(cx)
            .focus_handle(cx)
            .is_focused(w)
    }));
}
