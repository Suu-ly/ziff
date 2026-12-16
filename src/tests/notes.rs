use super::*;
use crate::viewer::{Page, Row, Viewer};
use gpui::{Entity, VisualTestContext, point, px, size};

fn show_notes(view: &Entity<Viewer>, cx: &mut VisualTestContext, comments: &[&str]) {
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
