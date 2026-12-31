use super::*;
use crate::viewer::{Page, Viewer};
use gpui::{
    Bounds, Entity, FocusHandle, KeyUpEvent, Keystroke, MouseButton, Pixels, Point, ScrollHandle,
    VisualTestContext, point, px, size,
};

pub(super) fn press(cx: &mut VisualTestContext, key: &str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
    cx.run_until_parked();
}

fn focus(cx: &mut VisualTestContext, target: &FocusHandle) {
    cx.update(|w, _| w.focus(target));
    cx.run_until_parked();
}

fn focused(cx: &mut VisualTestContext, target: &FocusHandle) -> bool {
    cx.update(|w, _| target.is_focused(w))
}

pub(super) fn tab_to(cx: &mut VisualTestContext, target: &FocusHandle) {
    for _ in 0..30 {
        press(cx, "tab");
        if focused(cx, target) {
            return;
        }
    }
    panic!("Tab did not reach target");
}

fn active_tab(view: &Entity<Viewer>, cx: &mut VisualTestContext) -> FocusHandle {
    cx.update(|_, cx| {
        let v = view.read(cx);
        let tabs = if v.files.enabled {
            &v.file_tabs
        } else {
            &v.group_tabs
        };
        tabs.read(cx).active_focus().unwrap().clone()
    })
}

#[gpui::test]
fn file_tree_navigation_and_tab_order(cx: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "old").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "feature"]);
    for name in ["a", "b", "c"] {
        fs::write(root.join(format!("src/{name}.rs")), name).unwrap();
    }
    commit(root, "three files");
    let (_data, view, cx) = open_view(&repo, cx);
    press(cx, "cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let tree = cx.update(|_, cx| view.read(cx).tree_focus.clone());
    tab_to(cx, &tree);
    let row = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).files.tree.keyboard_row);
    assert_eq!(row(cx), Some(0));
    press(cx, "right");
    assert_eq!(row(cx), Some(0));
    press(cx, "right");
    assert_eq!(row(cx), Some(1));
    press(cx, "left");
    press(cx, "left");
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tree.rows().len()), 1);
    press(cx, "enter");
    press(cx, "down");
    assert!(cx.update(|_, cx| view.read(cx).files.tabs.is_empty()));
    press(cx, "enter");
    assert!(focused(cx, &tree));
    assert!(cx.update(|_, cx| view.read(cx).files.preview_tab.is_some()));
    press(cx, "shift-enter");
    assert!(cx.update(|_, cx| view.read(cx).files.preview_tab.is_none()));
    press(cx, "down");
    press(cx, "shift-enter");
    press(cx, "down");
    press(cx, "enter");
    assert!(focused(cx, &tree));
    let last = active_tab(&view, cx);
    focus(cx, &last);
    press(cx, "right");
    assert_eq!(cx.update(|_, cx| view.read(cx).files.active), Some(0));
    let first = active_tab(&view, cx);
    assert!(focused(cx, &first));
    press(cx, "left");
    assert!(focused(cx, &last));
    press(cx, "shift-tab");
    assert!(!cx.update(|w, cx| {
        view.read(cx)
            .file_tabs
            .read(cx)
            .focus
            .contains_focused(w, cx)
    }));
    press(cx, "tab");
    assert!(focused(cx, &last));
    press(cx, "tab");
    assert!(!focused(cx, &last));
    assert!(cx.update(|w, cx| last.contains_focused(w, cx)));
    press(cx, "shift-tab");
    assert!(focused(cx, &last));
    press(cx, "tab");
    press(cx, "enter");
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 2);
    let remaining = active_tab(&view, cx);
    assert!(focused(cx, &remaining));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.files.tree.toggle(Path::new("src"));
            cx.notify();
        })
    });
    cx.run_until_parked();
    focus(cx, &tree);
    assert_eq!(row(cx), Some(2));
}

fn open_overflowing_tabs(view: &Entity<Viewer>, cx: &mut VisualTestContext) -> ScrollHandle {
    press(cx, "cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    let scroll = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            for i in 0..14 {
                v.open_snapshot_file(
                    Path::new(&format!("file{i:02}.txt")),
                    OpenMode::Permanent,
                    cx,
                );
            }
            v.file_tabs.read(cx).scroll.clone()
        })
    });
    cx.run_until_parked();
    scroll
}

fn press_mouse(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Default::default());
    cx.run_until_parked();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
}

fn release_mouse(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    cx.run_until_parked();
}

pub(super) fn click_in_strip(
    cx: &mut VisualTestContext,
    strip: &ScrollHandle,
    target: &'static str,
) {
    // Refresh the cached strip to populate GPUI's debug selectors.
    advance_animation(cx, 16);
    let at = cx.debug_bounds(target).expect(target).center();
    assert!(strip.bounds().contains(&at));
    let before = strip.offset();
    press_mouse(cx, at);
    assert_eq!(strip.offset(), before, "{target} moved during the press");
    release_mouse(cx, at);
}

#[gpui::test]
fn file_tabs_stay_put_during_clicks_and_inactive_closes(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(14);
    let (_data, view, cx) = open_view(&repo, cx);
    let strip = open_overflowing_tabs(&view, cx);
    let last = active_tab(&view, cx);
    let offset = point(px(-40.), px(0.));
    assert!(strip.offset().x < offset.x);
    strip.set_offset(offset);
    for target in ["close-file01.txt", "close-file02.txt"] {
        click_in_strip(cx, &strip, target);
        assert_eq!(strip.offset(), offset);
        assert_eq!(active_tab(&view, cx), last);
    }
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 12);

    // The first tab is partially clipped. Reveal it only after release.
    click_in_strip(cx, &strip, "tab-file00.txt");
    assert_eq!(cx.update(|_, cx| view.read(cx).files.active), Some(0));
    assert_eq!(strip.offset().x, px(0.));

    strip.set_offset(point(-strip.max_offset().width, px(0.)));
    click_in_strip(cx, &strip, "close-file13.txt");
    assert!(strip.max_offset().width > px(0.));
    assert_eq!(strip.offset().x, -strip.max_offset().width);
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 11);

    // Closing the active tab must still show its replacement.
    press(cx, "cmd-w");
    assert_eq!(strip.offset().x, px(0.));
    assert_eq!(cx.update(|_, cx| view.read(cx).files.tabs.len()), 10);
}

#[gpui::test]
fn tab_and_close_focus_reveal_a_manually_hidden_tab(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(14);
    let (_data, view, cx) = open_view(&repo, cx);
    let scroll = open_overflowing_tabs(&view, cx);
    let last = active_tab(&view, cx);
    focus(cx, &last);
    press(cx, "shift-tab");
    for header in [true, false] {
        scroll.set_offset(Default::default());
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let right = || scroll.bounds_for_item(13).unwrap().right() + scroll.offset().x;
        assert!(right() > scroll.bounds().right());
        press(cx, "tab");
        assert!(cx.update(|w, cx| last.contains_focused(w, cx)));
        assert_eq!(focused(cx, &last), header);
        assert!(right() <= scroll.bounds().right());
    }
}

#[gpui::test]
fn diff_tree_focus_scrolls_without_changing_the_diff(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(42);
    let (_data, view, cx) = open_view(&repo, cx);
    let tree = cx.update(|_, cx| view.read(cx).tree_focus.clone());
    tab_to(cx, &tree);
    let before = cx.update(|_, cx| view.read(cx).active_file);
    for _ in 0..35 {
        press(cx, "down");
    }
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.active_file, before);
        assert_eq!(v.tree.keyboard_row, Some(35));
        assert!(v.tree_scroll().offset().y < px(0.));
    });
    let outline = cx.debug_bounds("Tree focus").unwrap();
    let viewport = cx.update(|_, cx| view.read(cx).tree_scroll().bounds());
    assert!(outline.top() >= viewport.top() && outline.bottom() <= viewport.bottom());
    press(cx, "enter");
    assert!(focused(cx, &tree));
    assert_eq!(cx.update(|_, cx| view.read(cx).active_file), Some(35));
}

#[gpui::test]
fn filter_focus_follows_the_switch_while_the_whole_row_toggles(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(900.)));
    let filters = cx.debug_bounds("Filters").unwrap();
    cx.simulate_click(filters.center(), Default::default());
    finish_transition(cx, crate::motion::FILTER_DURATION);

    let row = cx.debug_bounds("Reviewed files").unwrap();
    cx.simulate_click(row.center(), Default::default());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).state.show_reviewed));
    let check_ring = |cx: &mut VisualTestContext, selector| {
        let track = cx.debug_bounds(selector).unwrap();
        let ring = cx.debug_bounds("Filter switch focus").unwrap();
        assert_eq!(ring, track.dilate(px(3.)));
    };
    assert!(cx.debug_bounds("Filter switch focus").is_none());
    press(cx, "space");
    check_ring(cx, "Reviewed files switch");
    assert!(cx.update(|_, cx| view.read(cx).state.show_reviewed));
    press(cx, "tab");
    check_ring(cx, "Tests and specs switch");
    cx.simulate_mouse_move(row.center(), None, Default::default());
    cx.run_until_parked();
    check_ring(cx, "Tests and specs switch");
    let next = cx.debug_bounds("Tests and specs switch").unwrap();
    cx.simulate_click(next.center(), Default::default());
    cx.run_until_parked();
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.filter_switch_focus[1].is_focused(w));
        assert!(!v.colors.show_focus);
    });
    press(cx, "shift-tab");
    check_ring(cx, "Reviewed files switch");
}

#[gpui::test]
fn layout_indicator_follows_activation_and_workspace_motion_preference(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let data = tempfile::tempdir().unwrap();
    let mut state = State::for_repo(repo.path());
    state.split = false;
    state.save(data.path()).unwrap();
    let (view, cx) = open_profile(data.path(), None, cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let layout = cx.update(|_, cx| view.read(cx).layout_focus.handles.clone());
    let position = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let slide = &view.read(cx).layout_slide;
            let now = cx.background_executor().now();
            (slide.value_at(now), slide.moving_at(now))
        })
    };
    focus(cx, &layout[0]);
    press(cx, "right");
    assert_eq!(position(cx), (0., false));
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).state.split));
    assert!(focused(cx, &layout[1]));
    advance_animation(cx, WORKSPACE_MS / 2);
    let (x, moving) = position(cx);
    assert!(moving && x > 0. && x < 1.);
    advance_animation(cx, WORKSPACE_MS / 2);
    assert_eq!(position(cx), (1., false));
    let inline = cx.debug_bounds("Inline").unwrap();
    cx.simulate_click(inline.center(), Default::default());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).state.split));
    assert!(position(cx).1);
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle_animation(Animation::Workspace, cx)));
    assert_eq!(position(cx), (0., false));
    focus(cx, &layout[1]);
    press(cx, "space");
    assert_eq!(position(cx), (1., false));
}

#[gpui::test]
fn settings_scroll_and_confirm_only_on_activation(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(530.)));
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let servers = cx.debug_bounds("Language server group-kotlin-lsp").unwrap();
    let transitions = cx.debug_bounds("Diff / File transitions").unwrap();
    let editor = cx.debug_bounds("Open files in").unwrap();
    let font = cx.debug_bounds("Interface font").unwrap();
    let code = cx.debug_bounds("Code font").unwrap();
    let theme = cx.debug_bounds("Code theme").unwrap();
    let accent = cx.debug_bounds("Accent color Follow code theme").unwrap();
    assert!(servers.bottom() < transitions.top() && transitions.bottom() < editor.top());
    for pair in [editor, font, code, theme, accent].windows(2) {
        assert!(pair[0].bottom() < pair[1].top());
        assert_eq!(pair[0].size.width, pair[1].size.width);
    }
    let (trigger, layout, initial) = cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.setting_triggers[3].focus.clone(),
            v.layout_focus.handles.clone(),
            v.state.theme.clone(),
        )
    });
    focus(cx, &trigger);
    let viewport = cx.debug_bounds("Settings options").unwrap();
    let current = cx.debug_bounds("Code theme").unwrap();
    assert!(current.top() >= viewport.top() && current.bottom() <= viewport.bottom());
    press(cx, "enter");
    press(cx, "down");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.theme.clone()),
        initial
    );
    press(cx, "escape");
    assert!(focused(cx, &trigger));
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Settings));
    press(cx, "space");
    press(cx, "down");
    press(cx, "space");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.theme.clone()),
        THEMES[1]
    );
    assert!(focused(cx, &trigger));
    press(cx, "up");
    press(cx, "end");
    let options = cx.debug_bounds("Settings choices").unwrap();
    let last = cx.debug_bounds(THEMES.last().unwrap()).unwrap();
    assert!(
        last.top() >= options.top() && last.bottom() <= options.bottom(),
        "{last:?} in {options:?}"
    );
    press(cx, "tab");
    assert!(!focused(cx, &trigger));
    assert!(cx.update(|_, cx| view.read(cx).settings_menu.is_none()));
    press(cx, "shift-tab");
    assert!(focused(cx, &trigger));
    focus(cx, &layout[0]);
    let split = cx.update(|_, cx| view.read(cx).state.split);
    press(cx, "right");
    assert!(focused(cx, &layout[1]));
    assert_eq!(cx.update(|_, cx| view.read(cx).state.split), split);
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).state.split));
    for _ in 0..4 {
        press(cx, "tab");
    }
    press(cx, "space");
    assert!(cx.update(|_, cx| view.read(cx).state.always_open_definitions_in_file_view));
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let at = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("Missing {name}"))
        .center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

#[gpui::test]
fn revision_dropdown_restores_or_advances_focus(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let triggers = cx.update(|_, cx| view.read(cx).segment_focus.clone());
    for (name, index) in [
        ("Source", 0),
        ("Source commit", 1),
        ("Target", 2),
        ("Target commit", 3),
    ] {
        click(cx, name);
        cx.update(|w, cx| {
            let v = view.read(cx);
            let input = if index % 2 == 0 {
                &v.ui.branches
            } else {
                &v.ui.commits
            };
            assert!(input.read(cx).focus_handle(cx).is_focused(w));
            assert!(!v.colors.show_focus);
        });
        press(cx, "escape");
        assert!(focused(cx, &triggers[index]));
        assert!(cx.update(|_, cx| view.read(cx).colors.show_focus));
        press(cx, "enter");
        assert!(cx.update(|_, cx| view.read(cx).picker.is_some()));
        click(cx, name);
        assert!(cx.update(|_, cx| {
            let v = view.read(cx);
            v.picker.is_none() && !v.colors.show_focus
        }));
    }
    click(cx, "Source");
    press(cx, "tab");
    assert!(focused(cx, &triggers[1]));
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
    press(cx, "space");
    press(cx, "shift-tab");
    assert!(focused(cx, &triggers[0]));
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
}

#[gpui::test]
fn revision_dropdown_outside_click_reaches_the_destination_once(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "Source");
    click(cx, "Target commit");
    assert!(cx.debug_bounds("Commit picker").is_some());
    click(cx, "Picker search");
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.picker.is_some() && v.ui.commits.read(cx).focus_handle(cx).is_focused(w)
    }));
    click(cx, "Settings");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none() && v.page == Page::Settings);
        assert!(!v.colors.show_focus);
    });
    click(cx, "Target");
    click(cx, "Settings");
    assert!(cx.update(|_, cx| view.read(cx).page == Page::Review));
    press(cx, "cmd-p");
    click(cx, "Settings");
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.picker.is_none() && v.page == Page::Review
    }));
}

#[gpui::test]
fn keyboard_selection_does_not_reopen_the_branch_dropdown(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "Source");
    press(cx, "enter");
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none());
        assert!(v.segment_focus[0].is_focused(w) && v.colors.show_focus);
    });
}

#[gpui::test]
fn find_field_relinquishes_focus_to_its_navigation_buttons(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    press(cx, "cmd-f");
    advance_animation(cx, 300);
    cx.simulate_input("first");
    cx.run_until_parked();
    let field = cx.update(|_, cx| view.read(cx).ui.find.read(cx).focus_handle(cx));
    assert!(focused(cx, &field));
    press(cx, "tab");
    assert!(!focused(cx, &field));
    press(cx, "shift-tab");
    assert!(focused(cx, &field));
    click(cx, "Next match");
    assert!(!focused(cx, &field));
    click(cx, "Find query field");
    assert!(focused(cx, &field));
}

fn clip_top(
    cx: &mut VisualTestContext,
    scroll: &ScrollHandle,
    target: &'static str,
) -> Bounds<Pixels> {
    let button = cx.debug_bounds(target).expect(target);
    let top = scroll.bounds().top();
    scroll.set_offset(scroll.offset() + point(px(0.), top - button.center().y));
    advance_animation(cx, 16);
    let clipped = cx.debug_bounds(target).expect(target);
    assert!(
        clipped.top() < top && clipped.bottom() > top,
        "{target}: {clipped:?} at {top:?}"
    );
    clipped
}

fn click_across_frames(cx: &mut VisualTestContext, at: Point<Pixels>) {
    press_mouse(cx, at);
    release_mouse(cx, at);
}

#[gpui::test]
fn clipped_clear_button_clears_instead_of_recording(cx: &mut gpui::TestAppContext) {
    use crate::shortcuts::Command;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(440.)));
    let scroll = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_shortcuts(w, cx);
            v.shortcut_panel.as_ref().unwrap().scroll.clone()
        })
    });
    advance_animation(cx, 300);
    let button = clip_top(cx, &scroll, "Clear Toggle Review Notes");
    click_across_frames(cx, point(button.center().x, scroll.bounds().top() + px(1.)));
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.shortcut_panel.as_ref().unwrap().capture, None);
        assert!(v.state.shortcuts.hint(Command::Notes).is_empty());
    });
}

#[gpui::test]
fn clipped_filter_switch_toggles_on_release(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(400.)));
    click(cx, "Filters");
    finish_transition(cx, crate::motion::FILTER_DURATION);
    let scroll = cx.update(|_, cx| view.read(cx).filter_scroll.clone());
    let row = clip_top(cx, &scroll, "Reviewed files");
    click_across_frames(cx, point(row.center().x, scroll.bounds().top() + px(0.5)));
    assert!(!cx.update(|_, cx| view.read(cx).state.show_reviewed));
}

#[gpui::test]
fn clipped_settings_switch_toggles_on_release(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(400.)));
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let scroll = cx.update(|_, cx| view.read(cx).settings_scroll.clone());
    let before = cx.update(|_, cx| view.read(cx).state.show_line_signs);
    let row = clip_top(cx, &scroll, "Show line signs");
    click_across_frames(cx, point(row.center().x, scroll.bounds().top() + px(0.5)));
    assert_ne!(
        cx.update(|_, cx| view.read(cx).state.show_line_signs),
        before
    );
}

#[gpui::test]
fn clipped_note_edit_button_opens_the_editor(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    notes::show_notes(&view, cx, &["comment"; 12]);
    let scroll = cx.update(|_, cx| view.read(cx).notes_scroll.clone());
    let row = clip_top(cx, &scroll, "panel-note-actions-1");
    click_across_frames(
        cx,
        point(row.left() + px(16.), scroll.bounds().top() + px(0.5)),
    );
    assert!(cx.debug_bounds("Note editor fields").is_some());
}

#[gpui::test]
fn clipped_diff_checkbox_marks_the_file_reviewed(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let (list, header) = cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.scroll.clone(),
            v.rows.partition_point(|row| row.file() == 0),
        )
    });
    // Clip the second header at the bottom, away from the pinned header.
    list.scroll_to(gpui::ListOffset {
        item_ix: header - 18,
        offset_in_item: px(0.),
    });
    advance_animation(cx, 16);
    let button = cx.debug_bounds("review-file-1").unwrap();
    let window = cx.update(|w, _| w.viewport_size());
    let cut = list.viewport_bounds().bottom() - button.center().y;
    cx.simulate_resize(size(window.width, window.height - cut));
    advance_animation(cx, 16);
    let at = point(button.center().x, list.viewport_bounds().bottom() - px(0.5));
    let current = cx.debug_bounds("review-file-1").unwrap();
    assert!(current.contains(&at) && current.bottom() > list.viewport_bounds().bottom());
    click_across_frames(cx, at);
    assert!(cx.update(|_, cx| view.read(cx).reviewed.contains(&1)));
}

#[gpui::test]
fn shortcuts_show_initial_focus_and_return_to_the_find_field(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    click(cx, "Open Find");
    advance_animation(cx, 300);
    click(cx, "Find query field");
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(!v.colors.show_focus);
        assert!(v.ui.find.read(cx).focus_handle(cx).is_focused(w));
        view.update(cx, |v, cx| v.open_shortcuts(w, cx));
    });
    cx.run_until_parked();
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.shortcut_panel.as_ref().unwrap().rows[0].is_focused(w) && v.colors.show_focus
    }));
    press(cx, "escape");
    assert!(cx.update(|w, cx| {
        view.read(cx)
            .ui
            .find
            .read(cx)
            .focus_handle(cx)
            .is_focused(w)
    }));
}

#[gpui::test]
fn settings_preview_fonts_without_committing_and_restore_the_preferred_editor(
    cx: &mut gpui::TestAppContext,
) {
    use crate::interface::settings_menu::Setting;
    use crate::lsp::{LanguageAdapter, install::Status};
    let repo = panels::comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    let open = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.open_panel(Page::Settings, w, cx);
                v.panel_slide.finish();
            })
        });
        cx.run_until_parked();
    };
    let trigger = |cx: &mut VisualTestContext, field: Setting| {
        cx.update(|_, cx| view.read(cx).setting_triggers[field as usize].focus.clone())
    };
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.discover_editors = || crate::editor::discover().into_iter().skip(1).collect();
        })
    });
    open(cx);
    assert!(
        cx.debug_bounds("Setting value VS Code · Temporary")
            .is_some()
    );
    assert!(
        cx.debug_bounds("Language server action-sourcekit-lsp")
            .is_none()
    );
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(matches!(
            v.language_servers[&LanguageAdapter::Swift].read(cx).status,
            Status::Missing
        ));
        assert!(v.server_notices.current().is_none());
        assert_eq!(v.state.editor, "Cursor");
        assert_eq!(v.active_editor().unwrap().name, "VS Code");
    });
    let face = trigger(cx, Setting::InterfaceFont);
    focus(cx, &face);
    press(cx, "enter");
    advance_animation(cx, 150);
    press(cx, "down");
    let label = cx.debug_bounds("Preview label").unwrap();
    let sentence = cx.debug_bounds("Preview macOS System").unwrap();
    assert_eq!(label.left(), sentence.left());
    assert_eq!(label.bottom() + px(6.), sentence.top());
    press(cx, "escape");
    assert!(focused(cx, &face));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.interface_font),
        crate::fonts::InterfaceFont::GoogleSans
    );
    let code = trigger(cx, Setting::CodeFont);
    focus(cx, &code);
    press(cx, "enter");
    advance_animation(cx, 150);
    press(cx, "home");
    let bounds = cx.debug_bounds("Font preview").unwrap();
    let label = cx.debug_bounds("Preview label").unwrap();
    let first = cx.debug_bounds("Code preview line 0").unwrap();
    assert_eq!(label.left(), first.left());
    assert_eq!(label.bottom() + px(6.), first.top());
    let fonts = cx.update(|_, cx| view.read(cx).code_fonts.clone());
    for family in fonts {
        let id = format!("Preview {family}").leak();
        assert!(cx.debug_bounds(id).is_some());
        assert_eq!(cx.debug_bounds("Font preview").unwrap(), bounds);
        assert_eq!(cx.debug_bounds("Preview label").unwrap(), label);
        for id in ["Code preview line 0", "Code preview line 7"] {
            let line = cx.debug_bounds(id).unwrap();
            assert_eq!(line.size.height, px(18.));
            assert!(bounds.top() <= line.top() && line.bottom() <= bounds.bottom());
        }
        press(cx, "down");
    }
    press(cx, "escape");
    assert_eq!(State::load(data.path()).unwrap().editor, "Cursor");
    let editor = trigger(cx, Setting::Editor);
    focus(cx, &editor);
    press(cx, "enter");
    assert!(cx.debug_bounds("Cursor").is_none());
    press(cx, "escape");
    cx.update(|_, cx| view.update(cx, |v, _| v.discover_editors = crate::editor::discover));
    open(cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).active_editor().unwrap().name),
        "Cursor"
    );
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.discover_editors = || crate::editor::discover().into_iter().skip(1).collect();
        })
    });
    open(cx);
    focus(cx, &editor);
    press(cx, "enter");
    press(cx, "enter");
    assert_eq!(State::load(data.path()).unwrap().editor, "VS Code");
}

#[gpui::test]
fn settings_dropdown_focus_follows_keyboard_and_pointer_input(cx: &mut gpui::TestAppContext) {
    use crate::interface::settings_menu::Setting;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let (previous, trigger) = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            (
                v.setting_triggers[Setting::InterfaceFont as usize]
                    .focus
                    .clone(),
                v.setting_triggers[Setting::CodeFont as usize].focus.clone(),
            )
        })
    });
    cx.run_until_parked();
    let keyboard_focus =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).colors.show_focus);
    focus(cx, &previous);
    press(cx, "tab");
    assert!(focused(cx, &trigger) && keyboard_focus(cx));
    press(cx, "enter");
    assert!(!focused(cx, &trigger));
    press(cx, "home");
    assert!(cx.debug_bounds("Preview Hack").is_some());
    press(cx, "escape");
    assert!(focused(cx, &trigger) && keyboard_focus(cx));

    click(cx, "Code font");
    assert!(!focused(cx, &trigger) && !keyboard_focus(cx));
    press(cx, "escape");
    assert!(focused(cx, &trigger) && keyboard_focus(cx));
    press(cx, "enter");
    press(cx, "home");
    advance_animation(cx, 150);
    click(cx, "Hack");
    assert!(focused(cx, &trigger) && !keyboard_focus(cx));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.code_font.clone()),
        "Hack"
    );
}

#[gpui::test]
fn settings_trigger_corners_reverse_and_reset_when_focus_moves(cx: &mut gpui::TestAppContext) {
    use crate::interface::settings_menu::Setting;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let trigger = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            v.setting_triggers[Setting::CodeFont as usize].focus.clone()
        })
    });
    cx.run_until_parked();
    focus(cx, &trigger);
    let progress = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            let now = cx.background_executor().now();
            v.choices
                .frame("Code font", v.settings_menu.is_some(), now)
                .progress
        })
    };
    press(cx, "enter");
    assert_eq!(progress(cx), 0.);
    advance_animation(cx, 75);
    let opening = progress(cx);
    assert!(opening > 0. && opening < 1.);
    press(cx, "escape");
    assert_eq!(progress(cx), opening);
    advance_animation(cx, 75);
    let closing = progress(cx);
    assert!(closing > 0. && closing < opening);
    press(cx, "enter");
    assert_eq!(progress(cx), closing);
    advance_animation(cx, 150);
    assert_eq!(progress(cx), 1.);
    press(cx, "tab");
    assert!(cx.update(|_, cx| view.read(cx).settings_menu.is_none()));
    assert_eq!(progress(cx), 1.);
    advance_animation(cx, 150);
    assert_eq!(progress(cx), 0.);
}

#[gpui::test]
fn settings_dropdowns_scale_from_the_trigger_on_either_side(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(540.)));
    let scroll = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            v.settings_scroll.clone()
        })
    });
    cx.run_until_parked();
    let viewport = cx.debug_bounds("Settings options").unwrap();
    for name in ["Open files in", "Interface font", "Code font", "Code theme"] {
        for above in [false, true] {
            let row = cx.debug_bounds(name).unwrap();
            let center = if above {
                viewport.bottom() - px(30.)
            } else {
                viewport.top() + px(30.)
            };
            scroll.set_offset(scroll.offset() + point(px(0.), center - row.center().y));
            advance_animation(cx, 0);
            let trigger = cx.debug_bounds(name).unwrap();
            for animated in [true, false] {
                cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.floating = animated));
                click(cx, name);
                let opening = cx.debug_bounds("Settings dropdown").unwrap();
                let list = cx.debug_bounds("Settings choices").unwrap();
                advance_animation(cx, 150);
                let menu = cx.debug_bounds("Settings dropdown").unwrap();
                let choices = cx.debug_bounds("Settings choices").unwrap();
                assert_eq!(
                    (menu.left(), menu.right()),
                    (trigger.left(), trigger.right())
                );
                let scale = if animated { 0.97 } else { 1. };
                assert!((opening.size.width - menu.size.width * scale).abs() <= px(1.));
                assert!((opening.size.height - menu.size.height * scale).abs() <= px(1.));
                assert!((list.size.height - choices.size.height * scale).abs() <= px(1.));
                if !animated {
                    assert_eq!(opening, menu);
                }
                for frame in [opening, menu] {
                    let gap = if above {
                        trigger.top() - frame.bottom()
                    } else {
                        frame.top() - trigger.bottom()
                    };
                    assert!(
                        (gap - px(4.)).abs() <= px(1.),
                        "{name} above={above}: {frame:?} by {trigger:?}"
                    );
                }
                press(cx, "escape");
            }
        }
    }
}

#[gpui::test]
fn settings_scroll_hint_keeps_the_checked_theme_visible_and_padding_at_the_ends(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    let trigger = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            v.setting_triggers[3].focus.clone()
        })
    });
    cx.run_until_parked();
    focus(cx, &trigger);
    let last = THEMES.len() - 1;
    for selected in [0, last / 2, last] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = THEMES[selected].into();
                v.set_theme(w, cx);
            })
        });
        press(cx, "enter");
        for delta in [0, 75, 75] {
            advance_animation(cx, delta);
            let list = cx.debug_bounds("Settings choices").unwrap();
            let checked = cx.debug_bounds(THEMES[selected]).unwrap();
            assert!(
                checked.top() >= list.top() && checked.bottom() <= list.bottom(),
                "{selected}: {checked:?} in {list:?}"
            );
        }
        let list = cx.debug_bounds("Settings choices").unwrap();
        assert_eq!(list.size.height, px(264.));
        let partial = if selected == last {
            last - 6
        } else {
            (selected + 1).max(6)
        };
        assert_eq!(
            list.intersect(&cx.debug_bounds(THEMES[partial]).unwrap())
                .size
                .height,
            px(20.)
        );
        let wheel = |cx: &mut VisualTestContext, dy| {
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: list.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
            cx.run_until_parked();
        };
        wheel(cx, 1000.);
        assert_eq!(
            cx.debug_bounds(THEMES[0]).unwrap().top(),
            list.top() + px(4.)
        );
        wheel(cx, -12.);
        assert_eq!(
            cx.debug_bounds(THEMES[0]).unwrap().top(),
            list.top() - px(8.)
        );
        wheel(cx, -1000.);
        assert_eq!(
            cx.debug_bounds(THEMES[last]).unwrap().bottom(),
            list.bottom() - px(4.)
        );
        assert_eq!(
            cx.update(|_, cx| view.read(cx).state.theme.clone()),
            THEMES[selected]
        );
        // The exposed part of a row is interactive all the way to the panel edge.
        let (y, expected) = if selected == last {
            (list.top() + px(1.), last - 6)
        } else {
            wheel(cx, 1000.);
            (list.bottom() - px(1.), 6)
        };
        let at = point(list.center().x, y);
        cx.simulate_mouse_move(at, None, Default::default());
        cx.run_until_parked();
        cx.simulate_click(at, Default::default());
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| view.read(cx).state.theme.clone()),
            THEMES[expected]
        );
    }
}

#[gpui::test]
fn settings_code_fonts_fill_the_space_left_by_the_preview(cx: &mut gpui::TestAppContext) {
    use crate::interface::settings_menu::Setting;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(850.), px(540.)));
    let (trigger, scroll) = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            (
                v.setting_triggers[Setting::CodeFont as usize].focus.clone(),
                v.settings_scroll.clone(),
            )
        })
    });
    cx.run_until_parked();
    focus(cx, &trigger);
    // Leave 207 px for choices above the trigger, after the preview and gaps.
    let row = cx.debug_bounds("Code font").unwrap();
    scroll.set_offset(scroll.offset() + point(px(0.), px(413.) - row.top()));
    advance_animation(cx, 0);
    for font in ["Hack", "Menlo", "Droid Sans Mono"] {
        cx.update(|_, cx| view.update(cx, |v, _| v.state.code_font = font.into()));
        press(cx, "enter");
        advance_animation(cx, 150);
        let list = cx.debug_bounds("Settings choices").unwrap();
        let checked = cx.debug_bounds(font).unwrap();
        assert_eq!(cx.debug_bounds("Font preview").unwrap().top(), px(8.));
        assert_eq!(list.size.height, px(207.));
        assert!(checked.top() >= list.top() && checked.bottom() <= list.bottom());
        press(cx, "escape");
    }
}

#[gpui::test]
fn zoomed_font_menu_keeps_the_sample_and_options_independently_scrollable(
    cx: &mut gpui::TestAppContext,
) {
    use crate::interface::settings_menu::Setting;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(850.), px(540.)));
    let trigger = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            for _ in 0..6 {
                v.change_zoom(1, w, cx);
            }
            v.state.theme = "GitHub Dark".into();
            v.set_theme(w, cx);
            v.open_panel(Page::Settings, w, cx);
            v.panel_slide.finish();
            v.setting_triggers[Setting::CodeFont as usize].focus.clone()
        })
    });
    cx.run_until_parked();
    focus(cx, &trigger);
    // Put the row mid-panel so neither side fits all eight lines and an option.
    let row = cx.debug_bounds("Code font").unwrap();
    let viewport = cx.debug_bounds("Settings options").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let scroll = &v.settings_scroll;
            scroll
                .set_offset(scroll.offset() + point(px(0.), viewport.center().y - row.center().y));
            cx.notify();
        })
    });
    cx.run_until_parked();
    press(cx, "enter");
    let button = cx.debug_bounds("Code font").unwrap();
    advance_animation(cx, 150);
    let popup = cx.debug_bounds("Settings dropdown").unwrap();
    assert_eq!(
        (popup.left(), popup.right()),
        (button.left(), button.right())
    );
    assert!(
        popup.top() >= px(16.) && popup.bottom() <= px(524.),
        "{popup:?}"
    );
    let preview = cx.debug_bounds("Font preview").unwrap();
    let list = cx.debug_bounds("Settings choices").unwrap();
    assert_eq!(preview.bottom() + px(4.), list.top());
    // The preview leaves room for one complete option and both insets at 200%.
    assert_eq!(list.size.height, px(96.));
    let checked = cx.debug_bounds("Menlo").unwrap();
    assert!(checked.top() >= list.top() && checked.bottom() <= list.bottom());
    let before = cx.debug_bounds("Code preview line 7").unwrap();
    assert!(
        before.bottom() > preview.bottom(),
        "{before:?}, {preview:?}, {button:?}"
    );
    let scroll = cx.update(|_, cx| view.read(cx).settings_scroll.clone());
    let offset = scroll.offset();
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: preview.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-400.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Code preview line 7").unwrap().bottom() <= preview.bottom());
    press(cx, "end");
    assert_eq!(cx.debug_bounds("Font preview").unwrap(), preview);
    let last = cx.debug_bounds("Droid Sans Mono").unwrap();
    assert!(
        last.top() >= list.top() && last.bottom() <= list.bottom(),
        "{last:?} inside {list:?}"
    );
    assert_eq!(scroll.offset(), offset);
    click(cx, "Code font");
    assert!(cx.update(|_, cx| view.read(cx).settings_menu.is_none()));
}
