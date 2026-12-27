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
    check_ring(cx, "Reviewed files switch");
    press(cx, "space");
    assert!(cx.update(|_, cx| view.read(cx).state.show_reviewed));
    press(cx, "tab");
    check_ring(cx, "Tests and specs switch");
}

#[gpui::test]
fn settings_scroll_and_confirm_only_on_activation(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1220.), px(530.)));
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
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
}
