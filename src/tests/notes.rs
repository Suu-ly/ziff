use super::*;
use crate::viewer::{Page, Row, Viewer};
use gpui::{Entity, VisualTestContext, point, px, size};

pub(super) fn show_notes(view: &Entity<Viewer>, cx: &mut VisualTestContext, comments: &[&str]) {
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let start = Pos {
                file: 0,
                side: Side::Source,
                line: v.review.files[0]
                    .lines
                    .iter()
                    .position(|l| l.new == Some(1))
                    .unwrap(),
                byte: 0,
            };
            let note = Note::from_range(&v.review, start, Pos { byte: 3, ..start }).unwrap();
            v.state.notes = comments
                .iter()
                .map(|text| Note {
                    comment: text.to_string(),
                    ..note.clone()
                })
                .collect();
            v.anchors();
            v.rebuild();
            v.open_panel(Page::Notes, w, cx);
            v.panel_slide.finish();
            v.resolved_slide.set_animated(true, false);
        })
    });
    cx.run_until_parked();
}

fn delete_from(cx: &mut VisualTestContext, actions: &'static str) {
    let row = cx.debug_bounds(actions).unwrap();
    // Delete is the final 32 px button, with 4 px between buttons.
    let preceding = if actions.starts_with("inline") {
        3.
    } else {
        4.
    };
    cx.simulate_click(
        point(row.left() + px(36. * preceding + 16.), row.center().y),
        Default::default(),
    );
    cx.run_until_parked();
}

#[gpui::test]
fn deleting_a_wrapped_note_matches_resolve_and_saves_immediately(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    let long = "A long comment that wraps across the review panel. ".repeat(4);
    for (width, panel) in [(1440., "Docked panel"), (850., "Overlay panel")] {
        cx.simulate_resize(size(px(width), px(1050.)));
        show_notes(&view, cx, &["first", &long, "last"]);
        assert!(cx.debug_bounds(panel).is_some());
        let middle = cx.debug_bounds("open-slot-1").unwrap();
        let last = cx.debug_bounds("open-slot-2").unwrap();
        assert!(middle.size.height > last.size.height);
        delete_from(cx, "panel-note-actions-1");
        let saved = State::load(data.path()).unwrap();
        assert_eq!(
            saved
                .notes
                .iter()
                .map(|n| n.comment.as_str())
                .collect::<Vec<_>>(),
            ["first", "last"]
        );
        assert_eq!(cx.debug_bounds("exiting-open-slot-0").unwrap(), middle);
        assert_eq!(cx.debug_bounds("open-slot-1").unwrap(), last);
        assert!(cx.update(|_, cx| view.read(cx).notes_scroll.bounds_for_item(4).is_none()));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.copy_notes(None, cx);
                let text = cx.read_from_clipboard().unwrap().text().unwrap();
                assert!(!text.contains(&long));
                v.resolve_note(1, cx);
            })
        });
        for step in [30, 30, 90] {
            advance_animation(cx, step);
            let exit = cx.debug_bounds("exiting-open-slot-0").unwrap();
            let transfer = cx.debug_bounds("open-slot-1").unwrap();
            assert_eq!(exit.top(), middle.top());
            assert_eq!(exit.size.width, middle.size.width);
            assert!(exit.size.height > px(0.) && exit.size.height < middle.size.height);
            assert!((transfer.top() - exit.bottom()).abs() <= px(1.));
            let fraction = f32::from(exit.size.height) / f32::from(middle.size.height);
            let other = f32::from(transfer.size.height) / f32::from(last.size.height);
            assert!((fraction - other).abs() < 0.015);
        }
        advance_animation(cx, 149);
        assert!(cx.update(|_, cx| !view.read(cx).note_exits.is_empty()));
        advance_animation(cx, 1);
        // GPUI retains old debug bounds. Check the current scroll items and
        // animation state when asserting that a card has disappeared.
        assert!(cx.update(|_, cx| {
            let v = view.read(cx);
            v.note_exits.is_empty() && v.notes_scroll.bounds_for_item(3).is_none()
        }));
        assert_eq!(
            cx.debug_bounds("resolved-slot-1").unwrap().size.width,
            middle.size.width
        );
        let section_height = cx.update(|_, cx| {
            view.read(cx)
                .notes_scroll
                .bounds_for_item(2)
                .unwrap()
                .size
                .height
        });
        delete_from(cx, "panel-note-actions-1");
        advance_animation(cx, 50);
        assert!(cx.debug_bounds("exiting-resolved-slot-0").is_some());
        assert!(cx.debug_bounds("Resolved notes").is_some());
        assert!(cx.update(|_, cx| {
            view.read(cx)
                .notes_scroll
                .bounds_for_item(2)
                .unwrap()
                .size
                .height
                < section_height
        }));
        advance_animation(cx, 250);
        assert!(cx.update(|_, cx| view.read(cx).notes_scroll.bounds_for_item(2).is_none()));
        assert!(cx.debug_bounds("review-note-0").is_some());
    }
}

#[gpui::test]
fn deleting_inline_removes_highlights_before_the_last_panel_card_exits(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1440.), px(900.)));
    show_notes(&view, cx, &["only"]);
    let line = cx.update(|_, cx| view.read(cx).anchors[0].unwrap().1);
    assert!(cx.update(|_, cx| {
        !view
            .read(cx)
            .note_index
            .ranges(0, line, Some(Side::Source))
            .is_empty()
    }));
    delete_from(cx, "inline-note-actions-0");
    assert!(State::load(data.path()).unwrap().notes.is_empty());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.rows.contains(&Row::Note(0, 0)));
        assert!(v.note_index.ranges(0, line, Some(Side::Source)).is_empty());
    });
    let exit = cx.debug_bounds("exiting-open-slot-0").unwrap();
    cx.simulate_click(exit.center(), Default::default());
    // The previous actions must also be inert during the exit.
    delete_from(cx, "panel-note-actions-0");
    advance_animation(cx, 100);
    assert!(cx.update(|_, cx| view.read(cx).note_file.is_none()));
    assert!(cx.debug_bounds("Notes state illustration").is_none());
    assert!(cx.debug_bounds("exiting-open-slot-0").unwrap().size.height < exit.size.height);
    advance_animation(cx, 200);
    assert!(cx.debug_bounds("Notes state illustration").is_some());
    assert!(cx.update(|_, cx| view.read(cx).note_exits.is_empty()));
}

#[gpui::test]
fn rapid_deletions_keep_card_order_drafts_and_transfers(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["first", "middle", "edit", "moving", "last"]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.edit_note(2, false, w, cx);
            v.resolve_note(3, cx);
            v.copy_notes(Some(3), cx);
        })
    });
    advance_animation(cx, 48);
    let moving = cx.debug_bounds("open-slot-3").unwrap().size;
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let cached = v.note_sizes[&(3, false)];
            v.delete_note(1, cx);
            v.delete_note(0, cx);
            v.delete_note(2, cx);
            assert_eq!(v.note_sizes[&(1, false)], cached);
            assert!(v.note_transfers.contains_key(&1));
            assert!(v.copied.contains_key(&Some(1)));
            assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
            assert_eq!(
                v.note_exits
                    .iter()
                    .map(|e| e.note.comment.as_str())
                    .collect::<Vec<_>>(),
                ["first", "middle", "last"]
            );
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("open-slot-1").unwrap().size, moving);
    let first = cx.debug_bounds("exiting-open-slot-0").unwrap();
    let middle = cx.debug_bounds("exiting-open-slot-1").unwrap();
    let last = cx.debug_bounds("exiting-open-slot-2").unwrap();
    assert_eq!(first.bottom(), middle.top());
    assert_eq!(
        middle.bottom(),
        cx.debug_bounds("open-slot-0").unwrap().top()
    );
    assert_eq!(last.top(), cx.debug_bounds("open-slot-1").unwrap().bottom());
    assert!(cx.debug_bounds("Note editor fields").is_some());
    advance_animation(cx, 300);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.note_exits.is_empty() && v.note_transfers.is_empty());
        assert_eq!(v.ui.note.read(cx).value().as_ref(), "edit");
    });
}

#[gpui::test]
fn deleting_during_resolve_or_reopen_collapses_both_visible_parts(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    for reopen in [false, true] {
        show_notes(&view, cx, &["transfer"]);
        cx.update(|_, cx| view.update(cx, |v, cx| v.resolve_note(0, cx)));
        if reopen {
            advance_animation(cx, 300);
            cx.update(|_, cx| view.update(cx, |v, cx| v.resolve_note(0, cx)));
        }
        advance_animation(cx, 50);
        let open = cx.debug_bounds("open-slot-0").unwrap();
        let resolved = cx.debug_bounds("resolved-slot-0").unwrap();
        cx.update(|_, cx| view.update(cx, |v, cx| v.delete_note(0, cx)));
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("exiting-open-slot-0").unwrap(), open);
        assert_eq!(
            cx.debug_bounds("exiting-resolved-slot-0").unwrap(),
            resolved
        );
        advance_animation(cx, 50);
        assert!(cx.debug_bounds("exiting-open-slot-0").unwrap().size.height < open.size.height);
        assert!(
            cx.debug_bounds("exiting-resolved-slot-0")
                .unwrap()
                .size
                .height
                < resolved.size.height
        );
        advance_animation(cx, 250);
        assert!(cx.debug_bounds("Notes state illustration").is_some());
    }
}

#[gpui::test]
fn stale_delete_cannot_remove_the_note_that_shifted_into_its_slot(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["first", "second", "third"]);
    let row = cx.debug_bounds("panel-note-actions-1").unwrap();
    let at = point(row.left() + px(36. * 4. + 16.), row.center().y);
    stale::before_click(&view, cx, at, |v, _, cx| v.delete_note(0, cx));
    cx.update(|_, cx| {
        let notes = &view.read(cx).state.notes;
        assert_eq!(
            notes
                .iter()
                .map(|note| note.comment.as_str())
                .collect::<Vec<_>>(),
            ["second", "third"]
        );
    });
}

#[gpui::test]
fn stale_save_cannot_finish_a_replacement_draft(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["first", "second"]);
    cx.update(|w, cx| view.update(cx, |v, cx| v.edit_note(0, false, w, cx)));
    cx.run_until_parked();
    let at = cx.debug_bounds("Save note").unwrap().center();
    stale::before_click(&view, cx, at, |v, w, cx| v.edit_note(1, false, w, cx));
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.draft.as_ref().unwrap().0, Some(1));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "second");
    });
}

pub(super) fn assert_refresh_blocks_notes(
    v: &mut Viewer,
    w: &mut gpui::Window,
    cx: &mut gpui::Context<Viewer>,
) {
    assert!(!v.can_edit_notes());
    let revision = v.note_revision;
    let text = v.ui.note.read(cx).value();
    let anchor = v.inline_draft;
    assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
    assert_eq!(v.draft_row.is_some(), anchor.is_some());
    let (file, line, _) = v.anchors[0].unwrap();
    let start = Pos {
        file,
        side: Side::Source,
        line,
        byte: 0,
    };
    v.begin_range_note((start, Pos { byte: 1, ..start }), w, cx);
    v.edit_note(0, false, w, cx);
    v.edit_note(0, true, w, cx);
    v.save_note(w, cx);
    assert_eq!(v.note_revision, revision);
    assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
    assert_eq!(v.inline_draft, anchor);
    assert_eq!(v.ui.note.read(cx).value(), text);
}

pub(super) fn start_inline_note(view: &Entity<Viewer>, cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let line = v.review.files[0]
                .lines
                .iter()
                .position(|l| l.new == Some(1))
                .unwrap();
            let start = Pos {
                file: 0,
                side: Side::Source,
                line,
                byte: 1,
            };
            v.begin_range_note((start, Pos { byte: 4, ..start }), w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_input("draft");
}

#[gpui::test]
fn refresh_moves_a_new_draft_and_preserves_undo(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let file = repo.path().join("file00.txt");
    fs::write(&file, "first\nsecond\n").unwrap();
    commit(repo.path(), "unique selection");
    let (data, view, cx) = open_view(&repo, cx);
    start_inline_note(&view, cx);
    let original = cx.update(|_, cx| view.read(cx).inline_draft.unwrap());
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.inline_draft, Some(original));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "draft");
    });

    fs::write(repo.path().join("earlier.txt"), "another file").unwrap();
    fs::write(&file, "prefix\nfirst\nsecond\n").unwrap();
    commit(repo.path(), "move selected code");
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        let (file, line, _) = v.inline_draft.unwrap();
        assert_eq!(file, 1);
        assert_eq!(v.review.files[file].lines[line].new, Some(2));
        assert_eq!(v.rows[v.draft_row.unwrap()], Row::Draft(file));
        let (index, note) = v.draft.as_ref().unwrap();
        assert_eq!(*index, None);
        assert_eq!(note.rev, v.review.head);
        assert_eq!((note.first, note.last), (2, 2));
        assert_eq!(note.excerpt, "irs");
        assert_eq!(v.ui.note.read(cx).value().as_str(), "draft");
        assert!(v.state.notes.is_empty());
    });
    cx.dispatch_action(crate::menus::MenuUndo);
    assert!(cx.update(|_, cx| view.read(cx).ui.note.read(cx).value().is_empty()));
    cx.dispatch_action(crate::menus::MenuRedo);
    cx.simulate_keystrokes("enter");
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert_eq!(saved.notes[0].comment, "draft");
    assert_eq!(saved.notes[0].first, 2);
}

#[gpui::test]
fn refresh_discards_only_drafts_without_a_unique_matching_selection(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let file = repo.path().join("file00.txt");
    for (case, replacement) in [
        ("missing", "gone\nsecond\n"),
        ("changed context", "first\nchanged\n"),
        ("ambiguous", "first\nsecond\nfirst\nsecond\n"),
    ] {
        fs::write(&file, "first\nsecond\n").unwrap();
        commit(repo.path(), "original");
        let (data, view, cx) = open_view(&repo, cx);
        if case == "missing" {
            start_inline_note(&view, cx);
        } else {
            show_notes(&view, cx, &["saved"]);
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.save_review(crate::store::Change::Notes);
                    v.edit_note(0, case == "ambiguous", w, cx);
                })
            });
            cx.run_until_parked();
            cx.simulate_input("unsaved");
        }
        fs::write(&file, replacement).unwrap();
        commit(repo.path(), case);
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.can_edit_notes() && v.draft.is_none(), "{case}");
            assert!(v.inline_draft.is_none() && v.draft_row.is_none());
            assert!(!v.rows.iter().any(|row| matches!(row, Row::Draft(_))));
            assert!(v.toasts.ids().is_empty());
            if case == "missing" {
                assert!(v.state.notes.is_empty());
            } else {
                assert_eq!(v.state.notes[0].comment, "saved");
                assert_eq!(State::load(data.path()).unwrap().notes[0].comment, "saved");
            }
        });
    }
}

#[gpui::test]
fn refresh_rejects_a_renamed_draft_without_unique_context(cx: &mut gpui::TestAppContext) {
    for prefix in ["first\nchanged\n", "first\nsecond\nfirst\nsecond\n"] {
        let repo = repository();
        let root = repo.path();
        let tail = "third\nfourth\nfifth\nsixth\nseventh\neighth\nninth\ntenth\n";
        let original = format!("first\nsecond\n{tail}");
        fs::write(root.join("before.txt"), &original).unwrap();
        commit(root, "base");
        run(root, &["switch", "-qc", "topic"]);
        fs::write(root.join("before.txt"), format!("{original}extra\n")).unwrap();
        commit(root, "change");
        let (_data, view, cx) = open_view(&repo, cx);
        start_inline_note(&view, cx);
        run(root, &["mv", "before.txt", "after.txt"]);
        fs::write(root.join("after.txt"), format!("{prefix}{tail}extra\n")).unwrap();
        commit(root, "rename and change the context");
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.files[0].status, 'R');
            assert!(v.draft.is_none() && v.inline_draft.is_none());
            assert!(v.state.notes.is_empty());
        });
    }
}

#[gpui::test]
fn refresh_does_not_move_a_local_draft_to_an_unrelated_copy(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("existing.txt"), "first\nsecond\n").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("added.txt"), "first\nsecond\n").unwrap();
    commit(root, "add reviewed file");
    let (_data, view, cx) = open_view(&repo, cx);
    start_inline_note(&view, cx);
    run(root, &["mv", "added.txt", "unrelated.txt"]);
    commit(
        root,
        "replace addition with identical contents at a different path",
    );
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.files[0].path, Path::new("unrelated.txt"));
        assert!(v.draft.is_none() && v.inline_draft.is_none());
    });
}

#[gpui::test]
fn cancel_during_refresh_does_not_restore_the_draft(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "first\nsecond\n").unwrap();
    commit(repo.path(), "unique selection");
    let (_data, view, cx) = open_view(&repo, cx);
    for inline in [true, false] {
        show_notes(&view, cx, &["saved"]);
        let (release, gate) = async_channel::bounded(1);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.edit_note(0, inline, w, cx);
                v.comparison_gate = Some(gate);
            })
        });
        cx.run_until_parked();
        cx.simulate_input("unsaved");
        fs::write(repo.path().join("file01.txt"), format!("changed {inline}")).unwrap();
        commit(repo.path(), "new comparison");
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).incoming.is_some()));
        if inline {
            let cancel = cx.debug_bounds("Cancel").unwrap().center();
            cx.simulate_click(cancel, Default::default());
        } else {
            cx.simulate_keystrokes("escape");
        }
        assert!(cx.update(|_, cx| view.read(cx).draft.is_none()));
        release.try_send(()).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.can_edit_notes() && v.draft.is_none() && v.inline_draft.is_none());
            assert!(v.anchors[0].is_some());
            assert_eq!(v.state.notes[0].comment, "saved");
        });
    }
}

#[gpui::test]
fn refresh_preserves_inline_and_panel_edits_while_replacing_the_diff(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let file = repo.path().join("file00.txt");
    let mut source = "first\nsecond\nthird\n".to_owned();
    fs::write(&file, &source).unwrap();
    commit(repo.path(), "unique lines");
    let (data, view, cx) = open_view(&repo, cx);
    // Keep the panel docked while an inline editor is open.
    cx.simulate_resize(size(px(1440.), px(1050.)));
    let click_edit = |cx: &mut VisualTestContext| {
        let actions = cx.debug_bounds("panel-note-actions-1").unwrap();
        cx.simulate_click(
            point(actions.left() + px(16.), actions.center().y),
            Default::default(),
        );
    };
    for inline in [false, true] {
        show_notes(&view, cx, &["first", "second"]);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.save_review(crate::store::Change::Notes);
                v.edit_note(0, inline, w, cx);
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("new edits");
        source.insert_str(0, "inserted\n");
        fs::write(&file, &source).unwrap();
        commit(repo.path(), "changed");
        let (release, gate) = async_channel::bounded(1);
        let save = cx.debug_bounds("Save note").unwrap().center();
        stale::before_click(&view, cx, save, move |v, w, cx| {
            assert!(v.draft.is_some());
            assert_eq!(v.draft_row.is_some(), inline);
            v.comparison_gate = Some(gate);
            v.refresh(cx);
            assert_refresh_blocks_notes(v, w, cx);
        });
        click_edit(cx);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert!(v.incoming.is_some());
                assert_refresh_blocks_notes(v, w, cx);
                v.ui.note.update(cx, |input, cx| input.focus(w, cx));
            })
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("Diff note editor").is_some(), inline);
        assert!(cx.debug_bounds("Note text input").is_some());
        cx.simulate_keystrokes("cmd-a");
        cx.update(|w, cx| {
            use crate::menus::*;
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("blocked".into()));
            assert!(
                view.read(cx)
                    .ui
                    .note
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert!(!w.is_action_available(&MenuUndo, cx));
            assert!(!w.is_action_available(&MenuCut, cx));
            assert!(!w.is_action_available(&MenuDelete, cx));
            assert!(!w.is_action_available(&MenuPaste, cx));
        });
        cx.simulate_input("blocked");
        cx.simulate_keystrokes("backspace cmd-x cmd-z cmd-v enter");
        let save = cx.debug_bounds("Save note").unwrap().center();
        cx.simulate_click(save, Default::default());
        assert_eq!(
            cx.update(|_, cx| view.read(cx).ui.note.read(cx).value()),
            "new edits"
        );
        release.try_send(()).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.can_edit_notes());
            assert!(v.page == Page::Notes);
            assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
            assert_eq!(v.ui.note.read(cx).value().as_str(), "new edits");
            let anchor = v.anchors[0].unwrap();
            assert_eq!(v.review.files[anchor.0].lines[anchor.1].new, Some(2));
            assert_eq!(v.inline_draft, inline.then_some(anchor));
            assert_eq!(v.draft_row.is_some(), inline);
            assert_eq!(v.state.notes.len(), 2);
            assert_eq!(v.state.notes[0].comment, "first");
        });
        assert_eq!(State::load(data.path()).unwrap().notes[0].comment, "first");
        let save = cx.debug_bounds("Save note").unwrap().center();
        cx.simulate_click(save, Default::default());
        assert_eq!(
            State::load(data.path()).unwrap().notes[0].comment,
            "new edits"
        );
    }
}

#[gpui::test]
fn interrupted_refresh_reenables_the_original_draft(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let (release, gate) = async_channel::bounded(1);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            let start = Pos {
                file: 0,
                line: 2,
                side: Side::Source,
                byte: 0,
            };
            v.begin_range_note((start, Pos { byte: 1, ..start }), w, cx);
            assert!(v.inline_draft.is_some());
            v.comparison_gate = Some(gate);
        })
    });
    cx.run_until_parked();
    cx.simulate_input("keep this");
    let refresh = cx.debug_bounds("Refresh").unwrap().center();
    cx.simulate_click(refresh, Default::default());
    cx.run_until_parked();
    let pos = cx.debug_bounds("code-0-6-source").unwrap().center();
    interactions::click_count(cx, pos, 3);
    assert!(cx.update(|_, cx| view.read(cx).selection.is_some()));
    assert!(cx.debug_bounds("Add note").is_none());
    cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Default::default());
    cx.run_until_parked();
    let add = cx.debug_bounds("Context Add Note").unwrap().center();
    cx.simulate_click(add, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
    drop(release);
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.error.contains("interrupted"));
        assert!(v.can_edit_notes() && v.inline_draft.is_some());
        assert_eq!(v.ui.note.read(cx).value().as_str(), "keep this");
    });
    cx.simulate_click(add, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).ui.note.read(cx).value().is_empty()));
}

fn pause_refresh(
    repo: &Path,
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
) -> async_channel::Sender<()> {
    let (release, gate) = async_channel::bounded(1);
    fs::write(repo.join("other.txt"), "diff").unwrap();
    commit(repo, "advance source");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.comparison_gate = Some(gate);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).incoming.is_some()));
    release
}

#[gpui::test]
fn refresh_regression_copy_while_incoming_tree_is_visible(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["saved", "second"]);
    let release = pause_refresh(repo.path(), &view, cx);
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    });
    let button = cx.debug_bounds("Copy open notes").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
    assert!(
        copied.contains("saved") && copied.contains("second"),
        "clipboard = {copied}"
    );

    let actions = cx.debug_bounds("panel-note-actions-0").unwrap();
    let button = |i: f32| point(actions.left() + px(36. * i + 16.), actions.center().y);
    cx.simulate_click(button(1.), Default::default());
    let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
    assert!(copied.contains("saved") && !copied.contains("second"));
    // An unsupported editor exercises the command without launching an application.
    let request = cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.state.editor = "Test".into();
            v.editor_request
        })
    });
    cx.simulate_click(button(2.), Default::default());
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).editor_request), request + 1);
    release.try_send(()).unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn refresh_panel_actions_protect_the_draft_and_reject_stale_indices(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "first\nsecond\n").unwrap();
    commit(repo.path(), "unique selection");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1440.), px(1050.)));
    show_notes(&view, cx, &["first", "second", "third", "editing"]);
    cx.update(|w, cx| view.update(cx, |v, cx| v.edit_note(3, true, w, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("unsaved");
    let release = pause_refresh(repo.path(), &view, cx);
    let resolve = |cx: &mut VisualTestContext, selector: &'static str| {
        let row = cx.debug_bounds(selector).unwrap();
        point(row.left() + px(36. * 3. + 16.), row.center().y)
    };
    let at = resolve(cx, "panel-note-actions-3");
    cx.simulate_click(at, Default::default());
    delete_from(cx, "panel-note-actions-3");
    let card = cx.debug_bounds("review-note-0").unwrap();
    cx.simulate_click(card.center(), Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.note_file, None);
        assert_eq!(v.draft.as_ref().unwrap().0, Some(3));
        assert!(!v.state.notes[3].resolved);
    });

    // Removing an earlier note shifts a different, live note into the pressed slot.
    let at = resolve(cx, "panel-note-actions-1");
    stale::before_click(&view, cx, at, |v, _, cx| v.delete_note(0, cx));
    advance_animation(cx, 300);
    assert!(cx.update(|_, cx| view.read(cx).state.notes.iter().all(|n| !n.resolved)));
    let at = resolve(cx, "panel-note-actions-1");
    cx.simulate_click(at, Default::default());
    advance_animation(cx, 300);
    let disclosure = cx.debug_bounds("Resolved notes").unwrap();
    cx.simulate_click(disclosure.center(), Default::default());
    assert!(cx.update(|_, cx| !view.read(cx).resolved_slide.is_open()));
    delete_from(cx, "panel-note-actions-0");
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.state.notes.len(), 2);
        assert_eq!(v.state.notes[0].comment, "third");
        assert!(v.state.notes[0].resolved);
        assert_eq!(v.state.notes[1].comment, "editing");
        assert_eq!(v.draft.as_ref().unwrap().0, Some(1));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "unsaved");
        assert!(v.draft_row.is_some());
    });
}

#[gpui::test]
fn finishing_an_inline_draft_hides_the_newly_reviewed_file(cx: &mut gpui::TestAppContext) {
    for action in ["Cancel", "Save note"] {
        let repo = panels::comparison(1);
        let (data, view, cx) = open_view(&repo, cx);
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.show_reviewed = false;
                v.refilter(cx);
            })
        });
        start_inline_note(&view, cx);
        let check = cx.debug_bounds("review-file-0").unwrap().center();
        cx.simulate_click(check, Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.shown.is_empty() && v.draft_row.is_some());
            assert_eq!(v.tree.matches(), [0]);
            assert_eq!(v.tree.matching_count, 0);
        });
        let button = cx.debug_bounds(action).unwrap().center();
        cx.simulate_click(button, Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.draft.is_none() && v.draft_row.is_none());
            assert!(v.note_file.is_none() && v.active_file.is_none());
            assert!(v.rows.is_empty() && v.tree.matches().is_empty());
            assert!(v.reviewed.contains(&0) && !v.state.show_reviewed);
        });
        let saved = State::load(data.path()).unwrap();
        assert_eq!(saved.notes.len(), usize::from(action == "Save note"));
    }
}

#[gpui::test]
fn cancelling_a_draft_clears_selections_in_the_newly_hidden_file(cx: &mut gpui::TestAppContext) {
    for select_all in [false, true] {
        let repo = panels::comparison(1);
        let (_data, view, cx) = open_view(&repo, cx);
        start_inline_note(&view, cx);
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.show_reviewed = false;
                v.toggle_reviewed(0, cx);
            })
        });
        cx.run_until_parked();

        let at = cx.debug_bounds("code-0-6-source").unwrap().center();
        interactions::click_count(cx, at, 3);
        if select_all {
            cx.simulate_keystrokes("cmd-a");
        }
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.selected_diff.is_some(), select_all);
            assert!(v.selected_code().is_some());
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("unchanged".into()));
        });
        let cancel = cx.debug_bounds("Cancel").unwrap().center();
        cx.simulate_click(cancel, Default::default());
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-c");
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.rows.is_empty() && v.active_file.is_none());
            assert!(v.selection.is_none() && v.selected_diff.is_none());
            assert!(v.selection_drag.is_none() && v.selection_point.get().is_none());
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("unchanged")
            );
        });
    }
}

#[gpui::test]
fn hiding_a_draft_file_only_clears_the_stashed_diff_selection(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    start_inline_note(&view, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "file00.txt".into();
            v.refilter(cx);
            v.selected_diff = Some(0);
            v.switch_view(true, w, cx);
            v.open_snapshot_file(Path::new("file00.txt"), OpenMode::Permanent, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.files.diff_selection.whole, Some(0));
            v.selected_diff = Some(0);
            let text = v.selected_code().unwrap();
            v.cancel_note(w, cx);
            assert!(v.rows.is_empty());
            assert_eq!(v.selected_code(), Some(text));
            v.switch_view(false, w, cx);
            assert!(v.selected_code().is_none());
        })
    });
}

#[gpui::test]
fn cancelling_a_draft_preserves_a_selection_in_another_visible_file(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    start_inline_note(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "file00.txt".into();
            v.refilter(cx);
            v.jump(1, None, cx);
        })
    });
    cx.run_until_parked();
    let at = cx.debug_bounds("code-1-6-source").unwrap().center();
    interactions::click_count(cx, at, 3);
    let selection = cx.update(|_, cx| view.read(cx).selection.unwrap());
    assert_eq!(selection.0.file, 1);
    let cancel = cx.debug_bounds("Cancel").unwrap().center();
    cx.simulate_click(cancel, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.draft.is_none() && v.note_file.is_none());
        assert_eq!(v.active_file, Some(1));
        assert!(v.selection == Some(selection));
    });
}

#[gpui::test]
fn only_explicit_note_reveals_survive_inline_editing(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "  base\n\n").unwrap();
    commit(repo.path(), "whitespace only");
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["saved", "other"]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            let (_, line, _) = v.anchors[0].unwrap();
            let revealed = |v: &Viewer| {
                v.projection(0)
                    .is_none_or(|d| d.material(Side::Source, line))
            };
            for action in ["replace", "resolve", "navigate", "delete"] {
                v.state.show_whitespace = true;
                v.refilter(cx);
                v.edit_note(0, true, w, cx);
                v.state.show_whitespace = false;
                v.refilter(cx);
                assert!(v.shown.is_empty() && v.draft_row.is_some() && revealed(v));
                match action {
                    "replace" => v.edit_note(1, false, w, cx),
                    "resolve" => v.resolve_note(0, cx),
                    "delete" => v.delete_note(0, cx),
                    _ => {
                        v.go_to_note(1, w, cx);
                        v.cancel_note(w, cx);
                        assert_eq!(v.tree.matches(), [0]);
                        assert!(v.rows.contains(&Row::Note(0, 1)) && revealed(v));
                        v.edit_note(1, true, w, cx);
                        v.cancel_note(w, cx);
                        assert!(v.rows.contains(&Row::Note(0, 1)) && revealed(v));
                        continue;
                    }
                }
                assert!(v.rows.is_empty() && v.tree.matches().is_empty(), "{action}");
                assert!(!revealed(v), "{action}");
            }
        })
    });
}

#[gpui::test]
fn cancelling_a_whitespace_draft_keeps_the_find_result_visible(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let path = repo.path().join("mixed.txt");
    fs::write(&path, "first\nsecond\nold\n").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(&path, "  first\n  second\nnew\n").unwrap();
    commit(repo.path(), "mixed changes");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.show_whitespace = true;
            v.refilter(cx);
        })
    });
    start_inline_note(&view, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.toggle_whitespace(cx);
            v.show_find(Some("  second".into()), w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.hits.len(), 1);
            let first = v.inline_draft.unwrap().1;
            let second = v.hits[0].first;
            let visible = |v: &Viewer, line| {
                v.projection(0)
                    .is_none_or(|d| d.material(Side::Source, line))
            };
            assert!(visible(v, first) && visible(v, second));
            v.cancel_note(w, cx);
            assert!(!visible(v, first) && visible(v, second));
            assert_eq!(v.hits.len(), 1);
            v.close_find(w, cx);
            assert!(!visible(v, first) && !visible(v, second));
        })
    });
}

#[gpui::test]
fn replacing_the_diff_discards_filtered_inline_edits(cx: &mut gpui::TestAppContext) {
    for (source, exclude, show_whitespace) in [
        ("first\nsecond\n", "file00.txt", true),
        ("  base\n\n", "", false),
    ] {
        let repo = panels::comparison(1);
        fs::write(repo.path().join("file00.txt"), source).unwrap();
        commit(repo.path(), "unique selection");
        let (data, view, cx) = open_view(&repo, cx);
        show_notes(&view, cx, &["saved"]);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.exclude = exclude.into();
                v.state.show_whitespace = show_whitespace;
                v.refilter(cx);
                v.save();
                v.save_review(crate::store::Change::Notes);
                assert!(v.shown.is_empty());
                v.go_to_note(0, w, cx);
                v.edit_note(0, true, w, cx);
                assert!(v.draft_row.is_some());
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("unsaved");

        // Reapplying filters and refreshing unchanged commits keep the temporary reveal.
        cx.update(|_, cx| view.update(cx, |v, cx| v.refilter(cx)));
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.draft.is_some() && v.draft_row.is_some());
            assert_eq!(v.note_file, Some(0));
            assert_eq!(v.ui.note.read(cx).value().as_str(), "unsaved");
        });

        let release = pause_refresh(repo.path(), &view, cx);
        assert!(cx.update(|_, cx| view.read(cx).inline_draft.is_some()));
        release.try_send(()).unwrap();
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.draft.is_none() && v.inline_draft.is_none() && v.draft_row.is_none());
            assert!(v.note_file.is_none() && v.rows.iter().all(|row| row.file() == 1));
            assert_eq!(v.shown, [1]);
            assert_eq!(v.tree.matches(), [1]);
            assert_eq!(v.tree.matching_count, 1);
            assert_eq!(v.state.exclude, exclude);
            assert_eq!(v.state.show_whitespace, show_whitespace);
            assert!(v.anchors[0].is_some());
            assert_eq!(v.state.notes[0].comment, "saved");
            assert_eq!(State::load(data.path()).unwrap().notes[0].comment, "saved");
        });
    }
}

#[gpui::test]
fn replacing_the_diff_keeps_panel_edits_in_filtered_files(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    fs::write(repo.path().join("file00.txt"), "first\nsecond\n").unwrap();
    commit(repo.path(), "unique selection");
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["saved"]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "file00.txt".into();
            v.refilter(cx);
            v.edit_note(0, false, w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("panel edit");
    let release = pause_refresh(repo.path(), &view, cx);
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "panel edit");
        assert!(v.inline_draft.is_none() && v.note_file.is_none());
        assert_eq!(v.tree.matches(), [1]);
    });
}

#[gpui::test]
fn refresh_draft_follows_consecutive_renames_and_reordering(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let file = repo.path().join("file00.txt");
    fs::write(&file, "first\nsecond\nthird\n4\n5\n6\n7\n8\n9\n10\n").unwrap();
    commit(repo.path(), "base");
    run(repo.path(), &["switch", "-qc", "topic"]);
    fs::write(&file, "first\nsecond\nthird\n4\n5\n6\n7\n8\n9\n11\n").unwrap();
    commit(repo.path(), "unique");
    let (data, view, cx) = open_view(&repo, cx);
    start_inline_note(&view, cx);
    fs::write(repo.path().join("middle.txt"), "another file").unwrap();
    for (from, to, expected) in [
        ("file00.txt", "renamed.txt", 1),
        ("renamed.txt", "after.txt", 0),
    ] {
        run(repo.path(), &["mv", from, to]);
        commit(repo.path(), "rename");
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            let (file, first, last) = v.inline_draft.expect("draft follows the renamed file");
            assert_eq!(file, expected);
            assert_eq!(v.review.files[file].before, Path::new("file00.txt"));
            assert_eq!(v.review.files[file].path, Path::new(to));
            assert_eq!(v.review.files[file].lines[first].new, Some(1));
            assert_eq!(last, first);
            assert_eq!(v.rows[v.draft_row.unwrap()], Row::Draft(file));
            let note = &v.draft.as_ref().unwrap().1;
            assert_eq!(note.path, Path::new(to));
            assert_eq!(note.rev, v.review.head);
            assert_eq!(note.excerpt, "irs");
            assert_eq!(v.ui.note.read(cx).value().as_str(), "draft");
        });
    }
    cx.dispatch_action(crate::menus::MenuUndo);
    assert!(cx.update(|_, cx| view.read(cx).ui.note.read(cx).value().is_empty()));
    cx.dispatch_action(crate::menus::MenuRedo);
    cx.simulate_keystrokes("enter");
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert_eq!(saved.notes[0].comment, "draft");
    assert_eq!(saved.notes[0].path, Path::new("after.txt"));
    assert_eq!(saved.notes[0].first, 1);
}

#[gpui::test]
fn restart_requires_a_saved_review_and_no_open_note(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_notes(&view, cx, &["first"]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            for inline in [false, true] {
                v.edit_note(0, inline, w, cx);
                assert!(!v.prepare_restart(cx));
                assert!(v.draft.is_some());
                v.cancel_note(w, cx);
            }
            assert!(v.prepare_restart(cx));
        })
    });
}
