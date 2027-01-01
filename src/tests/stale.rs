use super::*;
use crate::viewer::Viewer;
use gpui::{
    Context, Entity, MouseButton, MouseDownEvent, MouseEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, VisualTestContext, Window, point, px,
};

// simulate_mouse_* goes through Window::dispatch_event. The test platform
// repaints dirty windows at the end of each update, so change the model
// during capture to run the painted listeners against the new state.
pub(super) fn before_event<E: MouseEvent>(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
    change: impl FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
) {
    let view = view.clone();
    cx.draw(
        Point::default(),
        gpui::Size::<gpui::AvailableSpace>::default(),
        |_, _| {
            gpui::canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    let mut change = Some(change);
                    w.on_mouse_event(move |_: &E, phase, w, cx| {
                        if phase.capture()
                            && let Some(change) = change.take()
                        {
                            view.update(cx, |v, cx| change(v, w, cx));
                        }
                    });
                },
            )
        },
    );
}

pub(super) fn before_click(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    change: impl FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
) {
    cx.simulate_mouse_down(position, MouseButton::Left, Default::default());
    before_event::<MouseUpEvent>(view, cx, change);
    cx.simulate_mouse_up(position, MouseButton::Left, Default::default());
    cx.run_until_parked();
}

fn source_files() -> tempfile::TempDir {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("a.rs"), "fn old() {}\n").unwrap();
    for name in ["b", "c"] {
        fs::write(
            root.join(format!("{name}.rs")),
            format!("let {name} = 1;\n").repeat(20),
        )
        .unwrap();
    }
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("a.rs"), "fn new() {}\n").unwrap();
    commit(root, "short diff");
    repo
}

fn show_source(view: &Entity<Viewer>, cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let row = cx.debug_bounds("tracked-1").unwrap();
    cx.simulate_click(row.center(), Default::default());
    cx.run_until_parked();
    let code = cx.debug_bounds("code-0-12-source").unwrap();
    assert!(cx.update(|_, cx| view.read(cx).files.text().unwrap().lines.len() > 12));
    point(code.left() + px(2.), code.center().y)
}

#[gpui::test]
fn file_mouse_events_before_diff_repaint(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    let at = show_source(&view, cx);
    before_event::<MouseMoveEvent>(&view, cx, |v, w, cx| v.switch_view(false, w, cx));
    cx.simulate_mouse_move(at, None, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && v.review.files[0].lines.len() < 12);
        assert!(v.selection.is_none() && v.diff_menu.is_none() && v.blame.is_none());
    });
}

#[gpui::test]
fn empty_diff_without_animation_rejects_old_file_click(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    run(repo.path(), &["restore", "--source=main", "a.rs"]);
    commit(repo.path(), "identical trees");
    let (_data, view, cx) = open_view(&repo, cx);
    let at = show_source(&view, cx);
    before_event::<MouseDownEvent>(&view, cx, |v, w, cx| {
        v.state.animations.workspace = false;
        v.switch_view(false, w, cx);
    });
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && v.review.files.is_empty() && !v.workspace.has_outgoing());
        assert!(v.selection.is_none() && v.selection_drag.is_none() && v.blame.is_none());
    });
}

#[gpui::test]
fn old_diff_cells_cannot_select_in_files_or_after_reversal(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let at = cx.debug_bounds("code-0-2-source").unwrap().center();
    before_event::<MouseDownEvent>(&view, cx, |v, w, cx| {
        v.switch_view(true, w, cx);
        v.switch_view(false, w, cx);
    });
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.files.enabled && v.selection.is_none() && v.blame.is_none());
    });
    advance_animation(cx, WORKSPACE_MS);
    before_event::<MouseMoveEvent>(&view, cx, |v, w, cx| v.switch_view(true, w, cx));
    cx.simulate_mouse_move(at, None, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.enabled && v.files.tab().is_none());
        assert!(v.selection.is_none() && v.blame.is_none());
    });
}

#[gpui::test]
fn file_header_menu_rejects_a_replaced_tab(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    let header = cx.debug_bounds("File header").unwrap().center();
    before_event::<MouseDownEvent>(&view, cx, |v, _, cx| {
        v.open_snapshot_file(Path::new("c.rs"), OpenMode::Permanent, cx);
    });
    cx.simulate_mouse_down(header, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(header, MouseButton::Right, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tab().unwrap().path, Path::new("c.rs"));
        assert!(v.diff_menu.is_none());
    });
}

// Keep the old header interactive until the refreshed file list arrives.
fn hold_file_listing(
    view: &Entity<Viewer>,
    cx: &mut VisualTestContext,
) -> async_channel::Sender<()> {
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.listing_gate = Some(gate);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.files.listing);
        assert_eq!(v.files.tab().unwrap().path, Path::new("b.rs"));
    });
    release
}

fn open_file_header_menu(view: &Entity<Viewer>, cx: &mut VisualTestContext) {
    let header = cx.debug_bounds("File header").unwrap().center();
    cx.simulate_mouse_down(header, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(header, MouseButton::Right, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let menu = view.read(cx).diff_menu.as_ref().unwrap();
        assert_eq!(menu.target.as_ref().unwrap().path, Path::new("b.rs"));
    });
}

#[gpui::test]
fn file_header_menu_closes_when_refresh_renames_the_tab(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    run(repo.path(), &["mv", "b.rs", "renamed.rs"]);
    commit(repo.path(), "rename active file");
    let release = hold_file_listing(&view, cx);
    open_file_header_menu(&view, cx);
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tab().unwrap().path, Path::new("renamed.rs"));
        assert!(v.diff_menu.is_none());
    });
}

#[gpui::test]
fn file_header_press_cannot_copy_the_renamed_path(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    run(repo.path(), &["mv", "b.rs", "renamed.rs"]);
    commit(repo.path(), "rename active file");
    let release = hold_file_listing(&view, cx);
    let header = cx.debug_bounds("File header").unwrap().center();
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into())));
    cx.simulate_mouse_down(header, MouseButton::Left, Default::default());
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.simulate_mouse_up(header, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).files.tab().unwrap().path,
            Path::new("renamed.rs")
        );
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep");
    });
    cx.simulate_click(header, Default::default());
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "renamed.rs"
    );
}

#[gpui::test]
fn file_header_menu_survives_removal_of_an_inactive_tab(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("c.rs"), OpenMode::Permanent, cx);
            v.open_snapshot_file(Path::new("b.rs"), OpenMode::Permanent, cx);
            assert_eq!(v.files.tabs.len(), 2);
        })
    });
    run(repo.path(), &["rm", "c.rs"]);
    commit(repo.path(), "remove inactive file");
    let release = hold_file_listing(&view, cx);
    open_file_header_menu(&view, cx);
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.files.tabs.len(), 1);
        assert_eq!(v.files.tab().unwrap().path, Path::new("b.rs"));
        assert!(v.diff_menu.is_some());
    });
}

#[gpui::test]
fn same_length_tab_replacement_only_accepts_new_hits(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    let at = show_source(&view, cx);
    // Warm both tabs so that switching replaces one valid line with another synchronously.
    for path in ["c.rs", "b.rs"] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open_snapshot_file(Path::new(path), OpenMode::Permanent, cx);
            })
        });
        cx.run_until_parked();
    }
    before_event::<MouseDownEvent>(&view, cx, |v, _, cx| {
        v.open_snapshot_file(Path::new("c.rs"), OpenMode::Permanent, cx);
        assert_eq!(v.files.text().unwrap().lines[12].text, "let c = 1;");
    });
    cx.simulate_click(at, Default::default());
    let generation = cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.selection.is_none() && v.selection_drag.is_none() && v.blame.is_none());
        v.hover.generation
    });
    cx.simulate_mouse_move(at, None, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).hover.generation > generation));
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.selection.unwrap().0.line, 12);
        assert!(v.blame.is_some());
    });
}

#[gpui::test]
fn filtering_and_folding_invalidate_rows_and_drag_geometry(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let check = cx.debug_bounds("review-file-0").unwrap().center();
    before_click(&view, cx, check, |v, _, cx| {
        v.state.exclude = "file00.txt".into();
        v.refilter(cx);
    });
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.reviewed.is_empty());
        assert_eq!(v.shown.as_slice(), &[1]);
    });
    let at = cx.debug_bounds("code-1-2-source").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).selection_drag.is_some()));
    before_event::<MouseMoveEvent>(&view, cx, |v, _, cx| {
        v.toggle_file(1);
        cx.notify();
    });
    cx.simulate_mouse_move(at, Some(MouseButton::Left), Default::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.collapsed.contains(&1) && v.selection_drag.is_none());
        assert!(v.blame.is_none());
    });
}

#[gpui::test]
fn surviving_header_rejects_an_old_press_but_accepts_enter(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let check = cx.debug_bounds("review-file-0").unwrap().center();
    cx.simulate_mouse_down(check, MouseButton::Left, Default::default());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.toggle_file(0);
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("review-file-0").unwrap().center(), check);
    cx.simulate_mouse_up(check, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).reviewed.is_empty()));
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    assert!(cx.update(|_, cx| view.read(cx).reviewed.contains(&0)));
}

#[gpui::test]
fn mouse_press_does_not_transfer_across_refresh(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let check = cx.debug_bounds("review-file-0").unwrap().center();
    let old = cx.update(|_, cx| view.read(cx).review.head.clone());
    cx.simulate_mouse_down(check, MouseButton::Left, Default::default());
    fs::write(repo.path().join("file00.txt"), "replacement\n").unwrap();
    commit(repo.path(), "replacement");
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert_ne!(old, cx.update(|_, cx| view.read(cx).review.head.clone()));
    assert_eq!(cx.debug_bounds("review-file-0").unwrap().center(), check);
    cx.simulate_mouse_up(check, MouseButton::Left, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).reviewed.is_empty()));
    cx.simulate_click(check, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).reviewed.contains(&0)));
}

#[gpui::test]
fn replaced_picker_results_ignore_the_old_row(cx: &mut gpui::TestAppContext) {
    use crate::navigation::{PickerKind, RefSide};
    let repo = panels::comparison(2);
    run(repo.path(), &["branch", "alternate"]);
    run(
        repo.path(),
        &["commit", "--allow-empty", "-qm", "newer revision"],
    );
    let (_data, view, cx) = open_view(&repo, cx);
    for (kind, row) in [
        (PickerKind::Files, "quick-file-0"),
        (PickerKind::Branch(RefSide::Source), "ref-0"),
        (PickerKind::Commit(RefSide::Source), "latest-0"),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.animations.floating = false;
                if kind == PickerKind::Files {
                    v.open_picker(w, cx);
                } else {
                    v.pick_revision(kind, w, cx);
                }
            })
        });
        cx.run_until_parked();
        let at = cx.debug_bounds(row).unwrap().center();
        before_click(&view, cx, at, |v, _, cx| {
            let p = v.picker.as_mut().unwrap();
            assert!(p.results.len() >= 2, "{:?}: {:?}", p.kind, p.results);
            p.set_results(p.results.iter().rev().copied().collect());
            cx.notify();
        });
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.picker.as_ref().unwrap().kind, kind);
                assert!(v.pending.is_none());
                v.dismiss_picker(w, cx);
            })
        });
    }
}

#[gpui::test]
fn old_context_action_cannot_consume_a_replacement_menu(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let open = |cx: &mut VisualTestContext| {
        let at = cx.debug_bounds("card-title-0").unwrap().center();
        cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
        cx.run_until_parked();
    };
    cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.floating = false));
    open(cx);
    let replacement = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            w.focus(&v.focus);
            cx.notify();
            v.diff_menu.take().unwrap()
        })
    });
    open(cx);
    let at = cx.debug_bounds("Context Copy File Path").unwrap().center();
    before_click(&view, cx, at, |v, _, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("original".into()));
        v.diff_menu = Some(replacement);
        cx.notify();
    });
    cx.update(|_, cx| {
        assert!(view.read(cx).diff_menu.is_some());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("original")
        );
    });
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| {
        assert!(view.read(cx).diff_menu.is_none());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("file00.txt")
        );
    });
}

#[gpui::test]
fn only_current_command_clicks_on_blank_space_cancel_a_definition_jump(
    cx: &mut gpui::TestAppContext,
) {
    use crate::lsp::{Definition, Position};

    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    let command = gpui::Modifiers {
        platform: true,
        ..Default::default()
    };
    for stale in [false, true] {
        let bounds = cx.debug_bounds("code-0-2-source").unwrap();
        let blank = point(bounds.right() - px(1.), bounds.center().y);
        before_event::<MouseDownEvent>(&view, cx, move |v, w, cx| {
            // Start the jump after any rebuild so only the old listener is stale.
            if stale {
                v.rebuild();
            }
            let target = Definition {
                path: "b.rs".into(),
                range: Position { line: 0, utf16: 0 }..Position { line: 0, utf16: 3 },
            };
            v.open_definition(target, w, cx);
            assert!(v.definition_pending());
        });
        cx.simulate_click(blank, command);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.definition_pending());
            if stale {
                assert!(v.files.enabled);
                assert_eq!(v.files.tab().unwrap().path, Path::new("b.rs"));
            } else {
                assert!(!v.files.enabled && v.files.tabs.is_empty());
            }
        });
    }
}

#[gpui::test]
fn old_definition_click_does_not_follow_a_new_request(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            v.hover.anchor = point(px(24.), px(24.));
            v.show_test_choices();
            cx.notify();
        })
    });
    let at = cx.debug_bounds("definition-choice-0").unwrap().center();
    before_click(&view, cx, at, |v, _, cx| {
        v.hover.reset();
        v.show_test_choices();
        cx.notify();
    });
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.definition_choices().is_some());
        assert!(!v.files.enabled && !v.definition_pending());
    });
}

#[gpui::test]
fn stale_documentation_link_cannot_open_a_url(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let show = |v: &mut Viewer, cx: &mut Context<Viewer>| {
        v.state.animations.floating = false;
        v.hover.reset();
        v.hover.anchor = point(px(100.), px(80.));
        v.hover.content = crate::hover::blocks("[Docs](https://example.org/docs)").into();
        cx.notify();
    };
    cx.update(|_, cx| view.update(cx, show));
    let at = cx.debug_bounds("Hover fragment 0").unwrap().center();
    before_click(&view, cx, at, move |v, _, cx| show(v, cx));
    assert!(cx.opened_url().is_none());
    cx.simulate_click(at, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.org/docs"));
}

#[gpui::test]
fn inactive_file_tree_and_tab_cannot_change_the_workspace(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    let tab = cx.update(|_, cx| view.read(cx).files.tab().unwrap().id);
    for selector in ["tracked-2", "close-b.rs"] {
        let at = cx.debug_bounds(selector).unwrap().center();
        before_click(&view, cx, at, |v, w, cx| v.switch_view(false, w, cx));
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert!(!v.files.enabled);
                assert_eq!(v.files.tab().unwrap().id, tab);
                assert_eq!(v.files.tabs.len(), 1);
                v.switch_view(true, w, cx);
            })
        });
        advance_animation(cx, WORKSPACE_MS);
    }
    let close = cx.debug_bounds("close-b.rs").unwrap().center();
    cx.simulate_click(close, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
}

#[gpui::test]
fn replaced_editor_warning_cannot_be_cancelled_by_an_old_click(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let show = |v: &mut Viewer, line: usize, cx: &mut Context<Viewer>| {
        v.editor_request += 1;
        v.state.animations.floating = false;
        v.editor_warning = Some(("local.rs".into(), line));
        cx.notify();
    };
    for keyboard in [false, true] {
        cx.update(|_, cx| view.update(cx, |v, cx| show(v, 1, cx)));
        let at = cx.debug_bounds("Cancel").unwrap().center();
        before_click(&view, cx, at, move |v, _, cx| show(v, 2, cx));
        assert_eq!(
            cx.update(|_, cx| view.read(cx).editor_warning.as_ref().unwrap().1),
            2
        );
        if keyboard {
            cx.simulate_keystrokes("escape");
        } else {
            cx.simulate_click(at, Default::default());
        }
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).editor_warning.is_none()));
    }
}

#[gpui::test]
fn reopening_a_picker_with_the_same_results_invalidates_the_old_click(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.floating = false;
            v.open_picker(w, cx);
        })
    });
    let at = cx.debug_bounds("quick-file-1").unwrap().center();
    before_click(&view, cx, at, |v, w, cx| {
        v.dismiss_picker(w, cx);
        v.open_picker(w, cx);
    });
    assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none());
        assert_eq!(v.active_file, Some(1));
    });
}

#[gpui::test]
fn edit_commands_follow_the_current_field_session(cx: &mut gpui::TestAppContext) {
    use crate::menus::{MenuPaste, MenuRedo, MenuUndo};
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("first".into()));
        view.update(cx, |v, cx| v.show_find(None, w, cx));
    });
    cx.update(|w, cx| assert!(w.is_action_available(&MenuPaste, cx)));
    cx.dispatch_action(MenuPaste);
    cx.dispatch_action(MenuUndo);
    assert!(cx.update(|_, cx| view.read(cx).ui.find.read(cx).value().is_empty()));
    cx.dispatch_action(MenuRedo);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.ui.find.read(cx).value().as_str(), "first");
            v.set_field(v.ui.find.clone(), "replacement", w, cx);
            cx.notify();
        })
    });
    cx.update(|w, cx| {
        assert!(!w.is_action_available(&MenuUndo, cx) && !w.is_action_available(&MenuRedo, cx));
        view.update(cx, |v, cx| {
            v.field_edits.remove(&v.ui.find.entity_id());
            cx.notify();
        });
    });
    cx.simulate_keystrokes("cmd-z cmd-shift-z");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).ui.find.read(cx).value()),
        "replacement"
    );
}

#[gpui::test]
fn old_tab_close_is_ignored_after_workspace_reversal(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let at = cx.debug_bounds("close-b.rs").unwrap().center();
    before_click(&view, cx, at, |v, w, cx| {
        v.switch_view(false, w, cx);
        v.switch_view(true, w, cx);
    });
    assert!(
        cx.update(|_, cx| view.read(cx).files.tab().is_some()),
        "tab closed after reversal"
    );
    advance_animation(cx, WORKSPACE_MS);
    let close = cx.debug_bounds("close-b.rs").unwrap().center();
    cx.simulate_click(close, Default::default());
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
}

#[gpui::test]
fn old_tab_clicks_cannot_activate_or_promote_a_preview_after_reversal(
    cx: &mut gpui::TestAppContext,
) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    let preview = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.animations.workspace = false;
            v.open_snapshot_file(Path::new("c.rs"), OpenMode::Permanent, cx);
            v.files.preview_tab.unwrap()
        })
    });
    cx.run_until_parked();
    let position = cx.update(|_, cx| {
        let v = view.read(cx);
        let scroll = &v.file_tabs.read(cx).scroll;
        scroll
            .bounds_for_item(v.files.tab_index(preview).unwrap())
            .unwrap()
            .center()
            + scroll.offset()
    });
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        before_event::<MouseUpEvent>(&view, cx, |v, w, cx| {
            v.switch_view(false, w, cx);
            v.switch_view(true, w, cx);
        });
        cx.simulate_event(MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let files = &view.read(cx).files;
            assert_eq!(files.tab().unwrap().path, Path::new("c.rs"));
            assert_eq!(files.preview_tab, Some(preview));
        });
    }
    interactions::click_count(cx, position, 2);
    cx.update(|_, cx| {
        let files = &view.read(cx).files;
        assert_eq!(files.tab().unwrap().id, preview);
        assert!(files.preview_tab.is_none());
    });
}

#[gpui::test]
fn old_tree_click_is_ignored_after_workspace_reversal(cx: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, cx);
    show_source(&view, cx);
    let at = cx.debug_bounds("tracked-2").unwrap().center();
    before_click(&view, cx, at, |v, w, cx| {
        v.state.animations.workspace = false;
        v.switch_view(false, w, cx);
        v.switch_view(true, w, cx);
    });
    let active = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).files.tab().unwrap().path.clone())
    };
    assert_eq!(active(cx), Path::new("b.rs"));
    cx.simulate_click(at, Default::default());
    assert_eq!(active(cx), Path::new("c.rs"));
}

fn open_tree_menu(cx: &mut VisualTestContext) {
    let row = cx.debug_bounds("sidebar-0").unwrap().center();
    cx.simulate_mouse_down(row, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(row, MouseButton::Right, Default::default());
    cx.run_until_parked();
}

#[gpui::test]
fn tree_menu_survives_a_refresh_with_unchanged_commits(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.floating = false));
    for open_before_refresh in [false, true] {
        if open_before_refresh {
            open_tree_menu(cx);
        }
        let (release, gate) = async_channel::bounded(1);
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.comparison_gate = Some(gate);
                v.refresh(cx);
            })
        });
        cx.run_until_parked();
        if !open_before_refresh {
            open_tree_menu(cx);
        }
        assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
        release.try_send(()).unwrap();
        cx.run_until_parked();
        assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
        cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into())));
        let at = cx.debug_bounds("Context Copy File Path").unwrap().center();
        cx.simulate_click(at, Default::default());
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("file00.txt".to_owned())
        );
    }
}

#[gpui::test]
fn replacing_the_tree_dismisses_its_menu_and_rejects_the_old_press(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.floating = false));
    open_tree_menu(cx);
    let at = cx.debug_bounds("Context Copy File Path").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    fs::write(repo.path().join("file00.txt"), "replacement").unwrap();
    commit(repo.path(), "replace the same file");
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
            v.comparison_gate = Some(gate);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.incoming.is_some() && v.diff_menu.is_none());
        assert!(v.focus.is_focused(w));
    });
    open_tree_menu(cx);
    assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.incoming.is_none() && v.diff_menu.is_none());
        assert!(v.focus.is_focused(w));
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("before")
        );
    });
}

#[gpui::test]
fn fold_control_keeps_keyboard_focus_across_rebuilds(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let fold = cx.debug_bounds("Collapse all").unwrap().center();
    cx.simulate_click(fold, Default::default());
    for count in [2, 0, 2] {
        cx.run_until_parked();
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert!(v.fold_focus.is_focused(w));
            assert_eq!(v.collapsed.len(), count);
        });
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
    }
}

#[gpui::test]
fn tab_menu_confirmation_cannot_close_files_after_switching_views(app: &mut gpui::TestAppContext) {
    let repo = source_files();
    let (_data, view, cx) = open_view(&repo, app);
    show_source(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open_snapshot_file(Path::new("c.rs"), OpenMode::Permanent, cx);
        })
    });
    advance_animation(cx, 0);
    groups::menu(cx, "tab-b.rs");
    groups::click(cx, "Context Close All");
    advance_animation(cx, 200);
    let confirm = cx.debug_bounds("Close All").unwrap().center();
    before_click(&view, cx, confirm, |v, w, cx| {
        v.switch_view(false, w, cx);
        v.switch_view(true, w, cx);
    });
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.group_dialog.is_none());
        assert_eq!(v.files.tabs.len(), 2);
        assert_eq!(v.files.tab().unwrap().path, Path::new("c.rs"));
    });
}
