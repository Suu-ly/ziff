use super::*;
use crate::viewer::{Page, Viewer};
use gpui::{Entity, FocusHandle, KeyUpEvent, Keystroke, VisualTestContext, px, size};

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

#[gpui::test]
fn tab_and_close_focus_reveal_a_manually_hidden_tab(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(14);
    let (_data, view, cx) = open_view(&repo, cx);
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
    let font = cx.debug_bounds("Google Sans").unwrap();
    assert!(servers.bottom() < transitions.top() && transitions.bottom() < font.top());
    let (themes, layout, initial) = cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.theme_focus.handles.clone(),
            v.layout_focus.handles.clone(),
            v.state.theme.clone(),
        )
    });
    focus(cx, &themes[0]);
    let viewport = cx.debug_bounds("Settings options").unwrap();
    let current = cx.debug_bounds(THEMES[0]).unwrap();
    assert!(
        current.top() >= viewport.top() && current.bottom() <= viewport.bottom(),
        "{current:?} vs {viewport:?} actual {:?}",
        cx.update(|_, cx| view.read(cx).settings_scroll.offset())
    );
    press(cx, "down");
    assert!(focused(cx, &themes[1]));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.theme.clone()),
        initial
    );
    press(cx, "tab");
    assert!(!themes.iter().any(|t| focused(cx, t)));
    press(cx, "shift-tab");
    assert!(focused(cx, &themes[0]));
    press(cx, "down");
    press(cx, "space");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).state.theme.clone()),
        THEMES[1]
    );
    let tick = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            v.choices
                .frame(
                    THEMES[1],
                    v.state.theme == THEMES[1],
                    cx.background_executor().now(),
                )
                .tick_started
        })
    };
    assert!(tick(cx).is_some());
    advance_animation(cx, 300);
    assert!(tick(cx).is_none());
    press(cx, "up");
    press(cx, "tab");
    assert!(!themes.iter().any(|t| focused(cx, t)));
    press(cx, "shift-tab");
    assert!(focused(cx, &themes[1]));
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
