use super::*;
use crate::{agent::Intent, viewer::Viewer};
use gpui::{Entity, MouseButton, VisualTestContext, point, px, size};
use serde_json::{Value, json};

pub(super) fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"))
        .center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

pub(super) fn menu(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"))
        .center();
    cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
    advance_animation(cx, 200);
}

fn hover_add(cx: &mut VisualTestContext) {
    let at = cx.debug_bounds("Context Add to group").unwrap().center();
    cx.simulate_mouse_move(at, None, Default::default());
    advance_animation(cx, 200);
}

fn add_to(cx: &mut VisualTestContext, choice: &'static str) {
    hover_add(cx);
    click(cx, choice);
    advance_animation(cx, 200);
}

pub(super) fn create(cx: &mut VisualTestContext, name: &str) {
    add_to(cx, "Group choice New group");
    cx.simulate_input(name);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn list(review: &Value) -> Intent {
    Intent::GroupList {
        review: review["review"].as_str().unwrap().into(),
        cursor: None,
    }
}

fn apply(listing: &Value, groups: Value) -> Intent {
    Intent::GroupApply {
        review: listing["review"].as_str().unwrap().into(),
        version: listing["version"].as_u64().unwrap(),
        plan: serde_json::from_value(json!({"groups":groups})).unwrap(),
    }
}

fn owners(cx: &mut VisualTestContext, view: &Entity<Viewer>) -> Vec<usize> {
    cx.update(|_, cx| {
        let v = view.read(cx);
        (0..v.review.files.len())
            .map(|file| v.groups.owner(file))
            .collect()
    })
}

fn group_tabs(cx: &mut VisualTestContext, view: &Entity<Viewer>) -> Vec<usize> {
    cx.update(|_, cx| view.read(cx).groups.tabs().map(|(id, _)| id).collect())
}

#[gpui::test]
fn header_counts_follow_filters_and_group_tabs(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, cx);
    let counts =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).header_counts().unwrap());
    let initial = counts(cx);
    assert_eq!(
        initial.all,
        Totals {
            files: 3,
            added: 150,
            removed: 1
        }
    );
    assert_eq!(initial.current(), initial.all);
    assert_eq!(initial.group, None);
    menu(cx, "sidebar-0");
    create(cx, "Payments");
    let payments_tab = cx.debug_bounds("tab-Payments").unwrap().center();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "file02.txt".into();
            v.refilter(cx);
        })
    });
    cx.run_until_parked();
    let unassigned = counts(cx);
    assert_eq!(unassigned.all, initial.all);
    assert_eq!(
        unassigned.filtered,
        Totals {
            files: 2,
            added: 100,
            removed: 1
        }
    );
    assert_eq!(
        unassigned.current(),
        Totals {
            files: 1,
            added: 50,
            removed: 0
        }
    );
    cx.simulate_click(payments_tab, Default::default());
    cx.run_until_parked();
    let payments = counts(cx);
    assert_eq!(payments.filtered, unassigned.filtered);
    assert_eq!(
        payments.current(),
        Totals {
            files: 1,
            added: 50,
            removed: 1
        }
    );
    click(cx, "Line counts");
    advance_animation(cx, 200);
    let panel = cx.debug_bounds("Line count breakdown").unwrap();
    let filtered = cx.debug_bounds("After filters").unwrap();
    let group = cx.debug_bounds("Within group").unwrap();
    assert!((group.top() - filtered.bottom() - px(16.)).abs() <= px(1.));
    assert!((panel.bottom() - group.bottom() - px(16.)).abs() <= px(1.));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.show_reviewed = false;
            v.toggle_reviewed(0, cx);
        })
    });
    cx.run_until_parked();
    let empty = counts(cx);
    assert_eq!(empty.current(), Totals::default());
    assert_eq!(empty.filtered, unassigned.current());
    assert_eq!(empty.all, initial.all);
    cx.simulate_keystrokes("escape cmd-d");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).files.enabled));
    assert_eq!(counts(cx), empty);
}

#[gpui::test]
fn counts_and_menus_scale_from_their_final_layout(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(12);
    let (_data, view, cx) = open_view(&repo, cx);
    for (theme, zoom_step) in [("GitHub Light", 0), ("GitHub Dark", 1)] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                v.change_zoom(zoom_step, w, cx);
            })
        });
        cx.run_until_parked();
        for animated in [true, false] {
            cx.update(|_, cx| view.update(cx, |v, _| v.state.animations.floating = animated));
            for selector in ["Line count breakdown", "Diff context menu"] {
                if selector == "Line count breakdown" {
                    click(cx, "Line counts");
                } else {
                    let at = cx.debug_bounds("sidebar-0").unwrap().center();
                    cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
                    cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
                    cx.run_until_parked();
                }
                let frames = [0, 25, 50, 75].map(|delta| {
                    advance_animation(cx, delta);
                    cx.debug_bounds(selector).unwrap()
                });
                let settled = frames[3];
                for (frame, ms) in frames.into_iter().zip([0, 25, 75, 150]) {
                    let scale = if animated {
                        0.97 + 0.03
                            * crate::motion::entrance_progress(std::time::Duration::from_millis(ms))
                    } else {
                        1.
                    };
                    assert!(
                        (frame.size.width - settled.size.width * scale).abs() <= px(1.),
                        "{selector} at {ms} ms: {frame:?} vs {settled:?}"
                    );
                    assert!((frame.size.height - settled.size.height * scale).abs() <= px(1.));
                }
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
            }
        }
    }
}

#[gpui::test]
fn line_count_dropdown_tracks_the_trigger_and_dismisses_first(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-f");
    click(cx, "Line counts");
    advance_animation(cx, 200);
    for (width, keys, zoom) in [
        (1220., "", 1.),
        (850., "cmd-=", 1.1),
        (850., "cmd-= cmd-= cmd-= cmd-= cmd-=", 2.),
        (650., "cmd-0", 1.),
    ] {
        cx.simulate_resize(size(px(width), px(700.)));
        if !keys.is_empty() {
            cx.simulate_keystrokes(keys);
        }
        advance_animation(cx, 200);
        let trigger = cx.debug_bounds("Line counts").unwrap();
        let settings = cx.debug_bounds("Settings").unwrap();
        let notes = cx.debug_bounds("Notes").unwrap();
        let before = notes.left() - trigger.right();
        let after = settings.left() - notes.right();
        assert!((before - after).abs() <= px(1.));
        assert!((before - px(8. * zoom)).abs() <= px(1.));
        let panel = cx.debug_bounds("Line count breakdown").unwrap();
        assert_eq!(trigger.size.height, settings.size.height);
        assert_eq!(trigger.center().y, settings.center().y);
        assert!((panel.right() - trigger.right()).abs() <= px(1.));
        assert!((panel.top() - trigger.bottom() - px(4. * zoom)).abs() <= px(1.));
        let label = cx.debug_bounds("All files").unwrap();
        let filtered = cx.debug_bounds("After filters").unwrap();
        let removed = cx.debug_bounds("Removed line counts").unwrap();
        for spacing in [
            label.left() - panel.left(),
            label.top() - panel.top(),
            panel.right() - removed.right(),
            panel.bottom() - filtered.bottom(),
            filtered.top() - label.bottom(),
        ] {
            assert!(
                (spacing - px(16. * zoom)).abs() <= px(1.),
                "{spacing:?} at {zoom}"
            );
        }
        assert!(cx.debug_bounds("Within group").is_none());
    }
    click(cx, "After filters");
    assert!(cx.update(|_, cx| view.read(cx).counts_open));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| view.read(cx).counts_open));
    assert!(cx.update(|_, cx| view.read(cx).find_open));
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.counts_focus.is_focused(w) && v.colors.show_focus
    }));
    keyboard::press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).counts_open));
    keyboard::press(cx, "tab");
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        !v.counts_open && v.notes_button_focus.is_focused(w)
    }));
    keyboard::press(cx, "shift-tab");
    keyboard::press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).counts_open));
    click(cx, "Line counts");
    assert!(!cx.update(|_, cx| view.read(cx).counts_open));
    click(cx, "Line counts");
    click(cx, "Settings");
    assert!(!cx.update(|_, cx| view.read(cx).counts_open));
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Settings));
    click(cx, "Line counts");
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|_, cx| view.read(cx).counts_open));
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Settings));
}

#[gpui::test]
fn file_and_diff_menus_move_the_current_file_and_confirm_closure(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (data, view, cx) = open_view(&repo, cx);
    click(cx, "review-file-0");
    menu(cx, "sidebar-0");
    hover_add(cx);
    let submenu = cx.debug_bounds("Group submenu").unwrap();
    assert_eq!(submenu.size, size(px(192.), px(48.)));
    assert_eq!(
        cx.debug_bounds("Diff context menu").unwrap().right() - submenu.left(),
        px(4.)
    );
    assert!(cx.debug_bounds("Group submenu list").is_none());
    click(cx, "Group choice New group");
    advance_animation(cx, 200);
    let field = cx.debug_bounds("New group").unwrap();
    assert_eq!(field.size, gpui::size(gpui::px(600.), gpui::px(48.)));
    cx.simulate_input("Discard");
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| !view.read(cx).groups.visible()));
    menu(cx, "card-title-0");
    create(cx, "Payments");
    let unassigned = cx.debug_bounds("tab-Unassigned").unwrap();
    let label = cx.debug_bounds("tab-label-Unassigned").unwrap();
    assert_eq!(label.left() - unassigned.left(), px(8. + 12. + 6.));
    assert_eq!(unassigned.right() - label.right(), px(12.));
    let payments = cx.debug_bounds("tab-label-Payments").unwrap();
    cx.simulate_mouse_move(payments.center(), None, Default::default());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("tab-label-Payments").unwrap(), payments);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 0);
        assert_eq!(v.shown, [1, 2]);
        assert_eq!(v.tree.matches(), &[1, 2]);
        assert_eq!(v.active_file, Some(1));
        assert!(v.reviewed.contains(&0));
    });
    menu(cx, "sidebar-2");
    add_to(cx, "Group choice Payments");
    click(cx, "tab-Payments");
    let payments = cx.debug_bounds("tab-Payments").unwrap();
    let close = cx.debug_bounds("close-Payments").unwrap();
    let label = cx.debug_bounds("tab-label-Payments").unwrap();
    assert_eq!(close.left() - label.right(), px(2.));
    assert_eq!(payments.right() - close.right(), px(6.));
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 2]);
    menu(cx, "sidebar-2");
    click(cx, "Context Remove from group");
    assert_eq!(owners(cx, &view), [1, 0, 0]);
    click(cx, "close-Payments");
    advance_animation(cx, 200);
    let dialog = cx.debug_bounds("Confirm close group").unwrap();
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.group_confirm_focus.is_focused(w) && v.colors.show_focus
    }));
    let title = cx.debug_bounds("Close group title").unwrap();
    let body = cx.debug_bounds("Close group body").unwrap();
    let actions = cx.debug_bounds("Close group actions").unwrap();
    assert_eq!(dialog.center(), point(px(610.), px(450.)));
    assert_eq!(title.top() - dialog.top(), px(24.));
    assert_eq!(title.left() - dialog.left(), px(24.));
    assert_eq!(body.top() - title.bottom(), px(16.));
    assert_eq!(actions.top() - body.bottom(), px(24.));
    assert_eq!(dialog.bottom() - actions.bottom(), px(24.));
    assert_eq!(dialog.right() - actions.right(), px(24.));
    cx.simulate_resize(size(px(900.), px(650.)));
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("Confirm close group").unwrap().center(),
        point(px(450.), px(325.))
    );
    click(cx, "Cancel");
    assert_eq!(owners(cx, &view), [1, 0, 0]);
    click(cx, "close-Payments");
    advance_animation(cx, 200);
    click(cx, "Close");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.groups.visible());
        assert!(v.header_counts().unwrap().group.is_none());
        assert_eq!(v.groups.active(), 0);
        assert_eq!(v.shown, [0, 1, 2]);
        assert!(v.reviewed.contains(&0));
    });
    assert!(State::load(data.path()).unwrap().groups.is_empty());
}

#[gpui::test]
fn group_name_errors_stay_inline_until_the_next_edit(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0");
    create(cx, "Payments");
    menu(cx, "sidebar-1");
    add_to(cx, "Group choice New group");
    let field = cx.debug_bounds("New group").unwrap();
    let input_x = cx.debug_bounds("Picker placeholder").unwrap().left();
    cx.simulate_input("Payments");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("New group"), Some(field));
    for submit in ["keyboard", "mouse"] {
        if submit == "keyboard" {
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
        } else {
            click(cx, "Create group");
        }
        let error = cx.debug_bounds("Group name error").unwrap();
        let icon = cx.debug_bounds("Error icon").unwrap();
        assert!((icon.left() - input_x).abs() <= px(1.));
        let panel = cx.debug_bounds("New group").unwrap();
        assert_eq!(panel.top(), field.top());
        assert_eq!(error.top(), field.bottom());
        assert!((cx.debug_bounds("Error text").unwrap().top() - field.bottom()).abs() <= px(1.));
        assert_eq!(error.bottom(), panel.bottom());
        assert!(error.size.height > px(0.));
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.toasts.ids().is_empty());
            assert_eq!(v.ui.quick.read(cx).value().as_str(), "Payments");
            assert_eq!(v.groups.data.named.len(), 1);
            assert_eq!(v.groups.owner(1), 0);
        });
        cx.simulate_input(" API");
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("New group"), Some(field));
        if submit == "keyboard" {
            cx.simulate_keystrokes("cmd-a");
            cx.simulate_input("Payments");
            cx.run_until_parked();
        }
    }
    click(cx, "Create group");
    assert_eq!(owners(cx, &view), [1, 2]);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).groups.data.named[1].name.clone()),
        "Payments API"
    );
}

#[gpui::test]
fn group_submenu_scrolls_only_names_and_keyboard_reaches_both_ends(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(26);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let names: Vec<_> = (0..25)
        .map(|i| {
            let name = if i == 0 {
                "Authorization and session handling for payments".to_string()
            } else {
                format!("Group {i}")
            };
            json!({"name":name,"files":[i]})
        })
        .collect();
    assert_eq!(
        send(cx, apply(&page, Value::Array(names)))["status"],
        "saved"
    );
    cx.simulate_resize(size(px(930.), px(560.)));
    cx.simulate_keystrokes("cmd-2");
    cx.run_until_parked();
    let long = cx
        .debug_bounds("tab-label-Authorization and session handling for payments")
        .unwrap();
    assert!(long.size.width > px(200.));
    let card = cx.debug_bounds("card-title-0").unwrap();
    let pos = point(card.right() - px(150.), card.center().y);
    cx.simulate_mouse_down(pos, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(pos, MouseButton::Right, Default::default());
    advance_animation(cx, 200);
    hover_add(cx);
    let main = cx.debug_bounds("Diff context menu").unwrap();
    let sub = cx.debug_bounds("Group submenu").unwrap();
    let header = cx.debug_bounds("Group submenu header").unwrap();
    let list = cx.debug_bounds("Group submenu list").unwrap();
    assert_eq!(main.size.width, px(192.));
    assert_eq!(sub.size.width, px(192.));
    assert_eq!(sub.right() - main.left(), px(4.));
    assert_eq!(list.top() - header.bottom(), px(2.));
    assert!(list.bottom() <= px(556.));
    let name = "Group choice Authorization and session handling for payments";
    let first = cx.debug_bounds(name).unwrap();
    assert_eq!(first.top(), list.top() + px(4.));
    let label = cx.debug_bounds("Group label 1").unwrap();
    assert!(label.size.width < long.size.width);
    assert!(label.right() <= first.right() - px(12. + 8. + 16.));
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("Group submenu header"), Some(header));
    assert!(cx.debug_bounds(name).unwrap().top() < first.top());
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    let last = cx.debug_bounds("Group choice Group 24").unwrap();
    assert!(last.bottom() <= list.bottom(), "{last:?} {list:?}");
    assert_eq!(cx.debug_bounds("Group submenu header"), Some(header));
    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    assert!(cx.debug_bounds(name).unwrap().top() >= list.top());
    cx.simulate_keystrokes("up up enter");
    cx.run_until_parked();
    assert_eq!(owners(cx, &view)[0], 25);
}

#[gpui::test]
fn group_submenu_stays_in_bounds_at_double_zoom(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            for _ in 0..6 {
                v.change_zoom(1, w, cx);
            }
        })
    });
    cx.run_until_parked();
    menu(cx, "sidebar-0");
    hover_add(cx);
    let sub = cx.debug_bounds("Group submenu").unwrap();
    assert_eq!(sub.size, size(px(384.), px(96.)));
    let main = cx.debug_bounds("Diff context menu").unwrap();
    assert_eq!(main.size.width, sub.size.width);
    cx.simulate_resize(size(px(740.), px(900.)));
    cx.run_until_parked();
    let main = cx.debug_bounds("Diff context menu").unwrap();
    let sub = cx.debug_bounds("Group submenu").unwrap();
    assert_eq!(main.size.width, sub.size.width);
    assert!(main.left().min(sub.left()) >= px(8.));
    assert!(main.right().max(sub.right()) <= px(732.));
    let overlap = main.right().min(sub.right()) - main.left().max(sub.left());
    assert!((overlap - px(8.)).abs() < px(1.));
    click(cx, "Group choice New group");
    advance_animation(cx, 200);
    assert!(cx.debug_bounds("New group").is_some());
}

#[gpui::test]
fn folder_actions_include_filtered_descendants_and_only_remove_from_active_group(
    cx: &mut gpui::TestAppContext,
) {
    let repo = repository();
    let root = repo.path();
    fs::write(root.join("base"), "base").unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::create_dir_all(root.join("src/sub")).unwrap();
    for path in ["src/a.txt", "src/b.txt", "src/sub/hidden.txt", "src2/c.txt"] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), path).unwrap();
    }
    commit(root, "changes");
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "**/hidden.txt".into();
            v.refilter(cx);
            assert_eq!(v.shown, [0, 1, 3]);
        })
    });
    cx.run_until_parked();
    menu(cx, "folder-src");
    create(cx, "Payments");
    assert_eq!(owners(cx, &view), [1, 1, 1, 0]);
    click(cx, "tab-Payments");
    menu(cx, "card-title-0");
    create(cx, "API");
    assert_eq!(owners(cx, &view), [2, 1, 1, 0]);
    menu(cx, "folder-src");
    click(cx, "Context Remove from group");
    assert_eq!(owners(cx, &view), [2, 0, 0, 0]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 1);
        assert!(v.shown.is_empty() && v.tree.matches().is_empty());
    });
    assert!(cx.debug_bounds("No files in this group").is_some());
    click(cx, "tab-Unassigned");
    menu(cx, "folder-src");
    add_to(cx, "Group choice Payments");
    assert_eq!(owners(cx, &view), [1, 1, 1, 0]);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "src2/**".into();
            v.refilter(cx);
            assert!(v.shown.is_empty());
            assert_eq!(v.groups.tabs().next().unwrap().0, 0);
            v.state.exclude.clear();
            v.refilter(cx);
            assert_eq!(v.shown, [3]);
        })
    });
    cx.simulate_keystrokes("cmd-2");
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 1, 2]);
    click(cx, "tab-Unassigned");
    menu(cx, "folder-src2");
    add_to(cx, "Group choice Payments");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 1);
        assert_eq!(v.active_file, Some(3));
        assert_eq!(v.groups.index(), 0);
    });
}

#[gpui::test]
fn last_assignment_follows_the_file_and_shortcuts_skip_unassigned(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (data, view, cx) = open_view(&repo, app);
    menu(cx, "sidebar-0");
    create(cx, "API");
    menu(cx, "sidebar-1");
    create(cx, "UI");
    menu(cx, "sidebar-2");
    add_to(cx, "Group choice UI");
    assert_eq!(group_tabs(cx, &view), [1, 2]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 2);
        assert_eq!(v.shown, [1, 2]);
        assert_eq!(v.active_file, Some(2));
    });
    cx.simulate_keystrokes("cmd-1");
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 1);
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 2);
    cx.update(|_, cx| view.update(cx, |v, _| v.state.cycle_recent_tabs = true));
    cx.simulate_keystrokes("ctrl-tab");
    cx.simulate_modifiers_change(Default::default());
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 1);

    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(group_tabs(cx, &view), [1, 2]);
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0]);
    menu(cx, "sidebar-0");
    click(cx, "Context Remove from group");
    assert_eq!(group_tabs(cx, &view), [0, 1, 2]);
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 1);
    click(cx, "tab-Unassigned");
    menu(cx, "sidebar-0");
    create(cx, "New");
    assert_eq!(group_tabs(cx, &view), [1, 2, 3]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.groups.active(), 3);
        assert_eq!(v.active_file, Some(0));
    });
}

#[gpui::test]
fn stale_group_shortcuts_do_nothing_after_the_last_tab_closes(cx: &mut gpui::TestAppContext) {
    use crate::{shortcuts::FileTabCommand::*, snapshot::TabDirection::*};
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0");
    create(cx, "Only");
    click(cx, "close-Only");
    advance_animation(cx, 200);
    click(cx, "Close");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(v.groups.tabs().count(), 0);
            w.focus(&v.tree_focus);
            for cmd in [Close, Adjacent(Forward), Cycle(Backward), Last] {
                v.group_tab_command(&cmd, w, cx);
                assert!(v.tree_focus.is_focused(w));
            }
            assert_eq!(v.shown, [0]);
        })
    });
}

#[gpui::test]
fn last_assignment_discards_only_a_filtered_inline_draft(cx: &mut gpui::TestAppContext) {
    for (filtered, selected) in [(true, 1), (false, 0)] {
        let repo = panels::comparison(2);
        let (_data, view, cx) = open_view(&repo, cx);
        menu(cx, "sidebar-1");
        create(cx, "Others");
        notes::start_inline_note(&view, cx);
        if filtered {
            cx.update(|_, cx| {
                view.update(cx, |v, cx| {
                    v.state.exclude = "file00.txt".into();
                    v.refilter(cx);
                })
            });
            cx.run_until_parked();
        }
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.draft_row.is_some());
            assert_eq!(v.shown.is_empty(), filtered);
            assert_eq!(v.tree.matches(), [0]);
        });
        menu(cx, "sidebar-0");
        add_to(cx, "Group choice Others");
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.groups.active(), 1);
            assert_eq!(v.active_file, Some(selected));
            assert_eq!(v.draft.is_none(), filtered);
            assert_eq!(v.inline_draft.is_none(), filtered);
            assert_eq!(v.draft_row.is_none(), filtered);
            assert_eq!(v.tree.matches(), v.shown);
            assert!(v.state.notes.is_empty());
        });
    }
}

#[gpui::test]
fn cli_batches_and_manual_edits_share_one_version_and_save_atomically(
    cx: &mut gpui::TestAppContext,
) {
    let repo = panels::comparison(3);
    let (data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let initial = send(cx, Intent::Status);
    let before = send(cx, list(&initial));
    assert_eq!(before["files"][0]["group_id"], Value::Null);
    let saved = send(
        cx,
        apply(
            &before,
            json!([{"name":"API","files":[0,"file01.txt"]},{"name":"UI","files":[2]}]),
        ),
    );
    assert_eq!(saved["assigned_count"], 3, "{saved}");
    assert_eq!(saved["group_count"], 2);
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 1]);
    assert_eq!(group_tabs(cx, &view), [1, 2]);
    let after = send(cx, list(&initial));
    assert_eq!(saved["version"], after["version"]);
    let ui = &after["groups"][1]["id"];
    assert_eq!(after["files"][2]["group_id"], *ui);
    let move_file = || json!([{"id":ui,"files":[0]}]);
    assert_eq!(send(cx, apply(&after, move_file()))["status"], "saved");
    assert_eq!(owners(cx, &view), [2, 1, 2]);
    let stale = send(cx, list(&initial));
    click(cx, "tab-UI");
    menu(cx, "sidebar-0");
    click(cx, "Context Remove from group");
    assert_eq!(
        send(cx, apply(&stale, move_file()))["error"]["code"],
        "stale_groups"
    );
    let current = send(cx, list(&initial));
    let stored = fs::read(data.path().join("reviews.sqlite")).unwrap();
    for invalid in [
        json!([{"name":"Extra","files":[0]},{"id":1,"files":["file00.txt"]}]),
        json!([{"name":"Extra","files":[0,999]}]),
        json!([{"name":"Extra","files":["missing.txt"]}]),
        json!([{"id":999,"files":[1]}]),
        json!([{"name":"API","files":[0]}]),
    ] {
        assert_eq!(
            send(cx, apply(&current, invalid))["error"]["code"],
            "invalid_group_plan"
        );
    }
    assert_eq!(send(cx, list(&initial)), current);
    assert_eq!(
        fs::read(data.path().join("reviews.sqlite")).unwrap(),
        stored
    );
    fs::rename(
        data.path().join("reviews.sqlite"),
        data.path().join("previous.sqlite"),
    )
    .unwrap();
    fs::create_dir(data.path().join("reviews.sqlite")).unwrap();
    assert_eq!(
        send(cx, apply(&current, move_file()))["error"]["code"],
        "save_failed"
    );
    assert_eq!(send(cx, list(&initial)), current);
    assert_eq!(owners(cx, &view), [0, 1, 2]);
}

#[gpui::test]
fn shortcuts_filter_find_and_quick_open_without_affecting_file_tabs(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(4);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    send(
        cx,
        apply(
            &page,
            json!([{"name":"A","files":[0]},{"name":"B","files":[1]},{"name":"C","files":[2]}]),
        ),
    );
    let check = |cx: &mut VisualTestContext, keys: &str, id| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.groups.active(), id, "{keys}");
            assert_eq!(v.shown, [(id + 3) % 4]);
            assert_eq!(v.tree.matches(), v.shown);
        });
    };
    check(cx, "ctrl-tab", 1);
    check(cx, "ctrl-shift-tab", 0);
    check(cx, "cmd-9", 3);
    check(cx, "cmd-shift-]", 0);
    check(cx, "cmd-shift-[", 3);
    check(cx, "cmd-2", 1);
    check(cx, "cmd-3", 2);
    cx.update(|_, cx| view.update(cx, |v, _| v.state.cycle_recent_tabs = true));
    check(cx, "ctrl-tab", 1);
    check(cx, "ctrl-tab", 3);
    check(cx, "ctrl-shift-tab", 1);
    cx.simulate_modifiers_change(Default::default());
    check(cx, "ctrl-tab", 2);
    cx.simulate_modifiers_change(Default::default());
    check(cx, "cmd-shift-]", 3);
    check(cx, "cmd-1", 0);
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.to_vec()),
        [3]
    );
    cx.simulate_keystrokes("escape cmd-f");
    cx.simulate_input("first");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| view.read(cx).hits.len()), 25);
    cx.simulate_keystrokes("escape cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    click(cx, "tracked-0");
    menu(cx, "tracked-0");
    assert!(cx.debug_bounds("Context Add to group").is_none());
    cx.simulate_keystrokes("escape cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    check(cx, "cmd-2", 1);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).files.tab().unwrap().path,
            Path::new("file00.txt")
        )
    });
}

#[gpui::test]
fn hidden_inline_draft_survives_an_agent_move_and_refresh(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    fs::write(repo.path().join("file00.txt"), "first\nsecond\n").unwrap();
    commit(repo.path(), "unique lines");
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    notes::start_inline_note(&view, cx);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let result = send(cx, apply(&page, json!([{"name":"Draft","files":[0]}])));
    assert_eq!(result["status"], "saved");
    fs::write(repo.path().join("extra.txt"), "new").unwrap();
    commit(repo.path(), "other change");
    click(cx, "Refresh");
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.shown, [0, 2]);
        assert_eq!(v.tree.matches(), v.shown);
        assert!(v.visible_inline_draft().is_none() && v.draft_row.is_none());
        assert!(v.inline_draft.is_some());
    });
    click(cx, "tab-Draft");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.visible_inline_draft().unwrap().file(), 1);
        assert!(v.draft_row.is_some());
        assert_eq!(v.ui.note.read(cx).value().as_str(), "draft");
    });
}

#[gpui::test]
fn working_file_groups_survive_latest_until_removed(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    fs::write(root.join("new.txt"), "local\n").unwrap();
    fs::write(root.join("other.txt"), "other\n").unwrap();
    let open = || Intent::Compare {
        direct: false,
        source: "topic".into(),
        target: "main".into(),
        source_rev: Some(git::WORKTREE.into()),
        target_rev: None,
    };
    let (data, view, cx) = open_view(&repo, app);
    let send = |cx: &mut VisualTestContext, intent| automation::request(cx, &view, root, intent);
    let review = send(cx, open());
    let page = send(cx, list(&review));
    let plan = json!([{"name":"Local","files":["new.txt","other.txt"]}]);
    assert_eq!(send(cx, apply(&page, plan))["status"], "saved");
    assert_eq!(owners(cx, &view), [0, 1, 1]);

    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(owners(cx, &view), [0]);
    assert!(group_tabs(cx, &view).is_empty());
    fs::write(root.join("new.txt"), "different contents\n").unwrap();
    automation::request(cx, &view, root, open());
    assert_eq!(owners(cx, &view), [0, 1, 1]);
    advance_animation(cx, 200);
    assert!(cx.debug_bounds("tab-Local").is_some(), "restored tab");
    click(cx, "tab-Local");
    menu(cx, "sidebar-1");
    click(cx, "Context Remove from group");

    let (view, cx) = open_profile(data.path(), None, app);
    automation::request(cx, &view, root, open());
    assert_eq!(owners(cx, &view), [0, 0, 1]);
    fs::remove_file(root.join("other.txt")).unwrap();
    click(cx, "Refresh");
    advance_animation(cx, 200);
    assert_eq!(group_tabs(cx, &view), [0, 1]);
    click(cx, "tab-Local");
    click(cx, "close-Local");
    advance_animation(cx, 200);
    click(cx, "Close");
    fs::write(root.join("other.txt"), "back\n").unwrap();
    let (view, cx) = open_profile(data.path(), None, app);
    automation::request(cx, &view, root, open());
    menu(cx, "sidebar-0");
    create(cx, "Replacement");
    assert_eq!(owners(cx, &view), [1, 0, 0]);
}

#[gpui::test]
fn group_persistence_follows_changed_files_and_git_renames(app: &mut gpui::TestAppContext) {
    let repo = repository();
    let root = repo.path();
    let text = (0..40).map(|i| format!("line {i}\n")).collect::<String>();
    fs::write(root.join("old.txt"), &text).unwrap();
    commit(root, "base");
    run(root, &["switch", "-qc", "topic"]);
    fs::write(root.join("old.txt"), format!("{text}changed\n")).unwrap();
    fs::write(root.join("edited.txt"), "first").unwrap();
    commit(root, "edit");
    let (data, view, cx) = open_view(&repo, app);
    let send = |cx: &mut VisualTestContext, intent| automation::request(cx, &view, root, intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let plan = || json!([{"name":"Saved","files":[0,1]}]);
    send(cx, apply(&page, plan()));
    click(cx, "tab-Saved");
    run(root, &["mv", "old.txt", "renamed.txt"]);
    fs::write(root.join("edited.txt"), "second").unwrap();
    fs::write(root.join("new.txt"), "new").unwrap();
    commit(root, "rename, modify and add");
    click(cx, "Refresh");
    assert_eq!(
        send(cx, apply(&page, plan()))["error"]["code"],
        "stale_review"
    );
    assert_eq!(owners(cx, &view), [1, 0, 1]);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.files[2].status, 'R');
        assert_eq!(v.shown, [0, 2]);
        assert_eq!(v.tree.matches(), v.shown);
    });
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(owners(cx, &view), [1, 0, 1]);
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [1]);
    click(cx, "tab-Saved");
    menu(cx, "sidebar-2");
    click(cx, "Context Remove from group");
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(owners(cx, &view), [1, 0, 0]);
}

#[gpui::test]
fn mr_and_branch_groups_stay_separate_across_restarts(app: &mut gpui::TestAppContext) {
    let (upstream, checkout) = integration::remote_review_checkout();
    // The fixture clones only main. A normal branch comparison needs a local ref.
    run(
        checkout.path(),
        &[
            "fetch",
            "-q",
            "origin",
            "remote-topic:refs/remotes/origin/remote-topic",
        ],
    );
    let fixture = || integration::fixture(upstream.path());
    let (data, view, cx) = open_with(&checkout, fixture(), app);
    let send = |cx: &mut VisualTestContext, intent| {
        automation::request(cx, &view, checkout.path(), intent)
    };
    let mr = || Intent::OpenReview {
        link: "review:21".into(),
        selection: None,
    };
    let local = || Intent::Compare {
        direct: false,
        source: "origin/remote-topic".into(),
        target: "origin/main".into(),
        source_rev: None,
        target_rev: None,
    };
    let review = send(cx, mr());
    assert_eq!(review["status"], "ready", "{review}");
    let page = send(cx, list(&review));
    assert_eq!(
        send(cx, apply(&page, json!([{"name":"MR","files":[0]}])))["status"],
        "saved"
    );
    let branches = send(cx, local());
    assert_eq!(branches["status"], "ready", "{branches}");
    let page = send(cx, list(&branches));
    assert_eq!(page["groups"], json!([]));
    assert_eq!(
        send(cx, apply(&page, json!([{"name":"Local","files":[0]}])))["status"],
        "saved"
    );
    let (view, cx) = open_profile(data.path(), fixture(), app);
    let send = |cx: &mut VisualTestContext, intent| {
        automation::request(cx, &view, checkout.path(), intent)
    };
    for (intent, name) in [(mr(), "MR"), (local(), "Local")] {
        let review = send(cx, intent);
        let page = send(cx, list(&review));
        assert_eq!(page["groups"][0]["name"], name);
        assert_eq!(page["files"][0]["group_id"], page["groups"][0]["id"]);
    }
}

#[gpui::test]
fn listing_includes_filtered_files_and_rejects_stale_cursors(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(130);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "*.txt".into();
            v.refilter(cx);
            assert!(v.shown.is_empty());
        })
    });
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    assert_eq!(page["files"].as_array().unwrap().len(), 128);
    let next = || Intent::GroupList {
        review: review["review"].as_str().unwrap().into(),
        cursor: Some(page["next_cursor"].as_str().unwrap().into()),
    };
    let end = send(cx, next());
    assert_eq!(end["files"][0]["id"], 128);
    assert_eq!(end["files"].as_array().unwrap().len(), 2);
    assert!(end["next_cursor"].is_null());
    send(cx, apply(&end, json!([{"name":"Last","files":[129]}])));
    assert_eq!(send(cx, next())["error"]["code"], "stale_groups");
}

#[gpui::test]
fn stale_confirmation_and_interrupted_refresh_leave_groups_intact(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let plan = || json!([{"name":"New","files":[1]}]);
    cx.simulate_keystrokes("cmd-a");
    menu(cx, "code-0-6-source");
    add_to(cx, "Group choice New group");
    cx.simulate_input("Selected");
    cx.run_until_parked();
    assert_eq!(send(cx, apply(&page, plan()))["error"]["code"], "busy");
    click(cx, "Create group");
    assert_eq!(owners(cx, &view), [1, 0]);
    menu(cx, "sidebar-1");
    cx.simulate_keystrokes("up right enter");
    cx.simulate_input("Other");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(owners(cx, &view), [1, 2]);
    click(cx, "tab-Selected");
    click(cx, "close-Selected");
    advance_animation(cx, 200);
    let confirm = cx.debug_bounds("Close").unwrap().center();
    stale::before_click(&view, cx, confirm, |v, w, cx| {
        v.dismiss_group_dialog(w, cx);
        v.open_group_dialog(
            crate::viewer::GroupDialog::Close {
                request: crate::viewer::TabMenu::new(v, crate::snapshot::TabId(2))
                    .unwrap()
                    .request(crate::viewer::CloseAction::One),
                return_focus: None,
            },
            w,
            cx,
        );
    });
    assert_eq!(owners(cx, &view), [1, 2]);
    cx.simulate_keystrokes("escape");
    let page = send(cx, list(&review));
    let (release, gate) = async_channel::bounded(1);
    cx.update(|_, cx| view.update(cx, |v, _| v.comparison_gate = Some(gate)));
    click(cx, "Refresh");
    assert_eq!(send(cx, apply(&page, plan()))["error"]["code"], "busy");
    drop(release);
    cx.run_until_parked();
    assert_eq!(send(cx, list(&review)), page);
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0]);
}

#[gpui::test]
fn cmd_w_confirms_only_the_active_named_group(cx: &mut gpui::TestAppContext) {
    use super::keyboard::press;
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0");
    create(cx, "A");
    menu(cx, "sidebar-1");
    create(cx, "B");

    click(cx, "tab-Unassigned");
    press(cx, "cmd-w");
    assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_none()));

    click(cx, "tab-B");
    menu(cx, "tab-A");
    press(cx, "cmd-w");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.diff_menu.is_some() && v.group_dialog.is_none());
        assert_eq!(v.groups.active(), 2);
    });
    press(cx, "escape");
    let focus = cx.update(|w, cx| w.focused(cx).unwrap());
    press(cx, "cmd-w");
    advance_animation(cx, 200);
    assert!(cx.debug_bounds("Confirm close group").is_some());
    press(cx, "cmd-w");
    assert_eq!(owners(cx, &view), [1, 2, 0]);
    press(cx, "escape");
    assert!(cx.update(|w, cx| focus.is_focused(w) && view.read(cx).group_dialog.is_none()));
    assert_eq!(owners(cx, &view), [1, 2, 0]);

    press(cx, "cmd-w");
    press(cx, "enter");
    assert_eq!(owners(cx, &view), [1, 0, 0]);
    click(cx, "tab-A");
    press(cx, "cmd-w");
    press(cx, "enter");
    press(cx, "cmd-w");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.groups.visible() && v.group_dialog.is_none());
        assert_eq!(v.shown, [0, 1, 2]);
    });
}

#[gpui::test]
fn close_group_keeps_tab_focus_inside_the_dialog(cx: &mut gpui::TestAppContext) {
    use super::keyboard::press;
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0");
    create(cx, "Only");
    let sidebar = cx.update(|_, cx| view.read(cx).sidebar_slide.is_open());
    for key in ["tab", "shift-tab"] {
        click(cx, "close-Only");
        advance_animation(cx, 200);
        press(cx, key);
        assert!(cx.update(|w, cx| view.read(cx).group_cancel_focus.is_focused(w)));
        press(cx, key);
        assert!(cx.update(|w, cx| view.read(cx).group_confirm_focus.is_focused(w)));
        press(cx, key);
        press(cx, "enter");
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.group_dialog.is_none());
            assert!(v.groups.visible());
            assert_eq!(v.sidebar_slide.is_open(), sidebar);
        });
    }
}

#[gpui::test]
fn group_tabs_stay_put_during_clicks_and_inactive_closes(cx: &mut gpui::TestAppContext) {
    use super::keyboard::{click_in_strip, press};
    let repo = panels::comparison(14);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let groups = (0..14)
        .map(|i| json!({"name":format!("Group {i}"),"files":[i]}))
        .collect();
    assert_eq!(
        send(cx, apply(&page, Value::Array(groups)))["status"],
        "saved"
    );
    press(cx, "cmd-9");
    let strip = cx.update(|_, cx| view.read(cx).group_tabs.read(cx).scroll.clone());
    let active = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).groups.active());
    let last = active(cx);
    let offset = point(px(-40.), px(0.));
    assert!(strip.offset().x < offset.x);
    strip.set_offset(offset);
    for key in ["escape", "enter"] {
        click_in_strip(cx, &strip, "close-Group 1");
        assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_some()));
        assert_eq!(strip.offset(), offset);
        press(cx, key);
        assert_eq!(strip.offset(), offset);
        assert_eq!(active(cx), last);
        assert_eq!(owners(cx, &view)[1] == 0, key == "enter");
    }
    // Confirming the close inserts Unassigned before the remaining groups.
    click_in_strip(cx, &strip, "tab-Group 0");
    assert_eq!(active(cx), owners(cx, &view)[0]);
}

#[gpui::test]
fn keyboard_group_tabs_restore_focus_after_close(cx: &mut gpui::TestAppContext) {
    use super::keyboard::{press, tab_to};
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, cx);
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    send(
        cx,
        apply(
            &page,
            json!([{"name":"A","files":[0]},{"name":"B","files":[1]}]),
        ),
    );
    let active = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            view.read(cx)
                .group_tabs
                .read(cx)
                .active_focus()
                .unwrap()
                .clone()
        })
    };
    let unassigned = active(cx);
    tab_to(cx, &unassigned);
    press(cx, "tab");
    assert!(!cx.update(|w, cx| {
        view.read(cx)
            .group_tabs
            .read(cx)
            .focus
            .contains_focused(w, cx)
    }));
    press(cx, "shift-tab");
    assert!(cx.update(|w, _| unassigned.is_focused(w)));
    press(cx, "left");
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 2);
    let last = active(cx);
    assert!(cx.update(|w, _| last.is_focused(w)));
    press(cx, "right");
    assert!(cx.update(|w, _| unassigned.is_focused(w)));
    press(cx, "right");
    press(cx, "tab");
    let close = cx.update(|w, cx| w.focused(cx).unwrap());
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).group_dialog.is_some()));
    press(cx, "escape");
    assert!(cx.update(|w, _| close.is_focused(w)));
    press(cx, "enter");
    press(cx, "enter");
    assert!(cx.update(|w, cx| {
        let v = view.read(cx);
        v.groups.active() == 0 && v.group_tabs.read(cx).active_focus().unwrap().is_focused(w)
    }));
    press(cx, "right");
    press(cx, "tab");
    press(cx, "enter");
    press(cx, "enter");
    assert!(
        cx.update(|w, cx| !view.read(cx).groups.visible() && view.read(cx).focus.is_focused(w))
    );
}

#[gpui::test]
fn note_navigation_paints_the_destination_on_the_first_group_frame(cx: &mut gpui::TestAppContext) {
    use crate::viewer::Row;
    let repo = panels::comparison(4);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(size(px(1560.), px(740.)));
    let send =
        |cx: &mut VisualTestContext, intent| automation::request(cx, &view, repo.path(), intent);
    let review = send(cx, Intent::Status);
    let page = send(cx, list(&review));
    let result = send(cx, apply(&page, json!([{"name":"UI","files":[1,2,3]}])));
    assert_eq!(result["status"], "saved");
    notes::show_notes(&view, cx, &["destination"]);
    let (line, range, file) = cx.update(|_, cx| {
        let review = &view.read(cx).review;
        let line = review.files[2]
            .lines
            .iter()
            .position(|l| l.new == Some(35))
            .unwrap();
        let start = Pos {
            file: 2,
            side: Side::Source,
            line,
            byte: 0,
        };
        let range = Note::from_range(review, start, Pos { byte: 3, ..start }).unwrap();
        (line, range, Note::for_file(review, 2))
    });
    for (note, target, split) in [
        (&range, Row::Note(2, 0), true),
        (&file, Row::Note(2, 0), false),
        (&range, Row::Code(2, Some(line), None), false),
        (&file, Row::Header(2), true),
    ] {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.notes[0] = Note {
                    comment: "A wrapped note in the second file. ".repeat(7),
                    resolved: !matches!(target, Row::Note(..)),
                    ..note.clone()
                };
                v.anchors();
                v.collapsed.insert(2);
                v.switch_layout(split, cx);
            })
        });
        cx.run_until_parked();
        let card = cx.debug_bounds("review-note-0").unwrap();
        let hit = point(card.left() + px(18.), card.top() + px(15.));
        cx.simulate_mouse_down(hit, MouseButton::Left, Default::default());
        cx.run_until_parked();
        cx.update(|_, cx| view.update(cx, |v, _| v.scroll_frames = Some(Vec::new())));
        cx.simulate_mouse_up(hit, MouseButton::Left, Default::default());
        cx.run_until_parked();
        cx.update(|w, cx| w.draw(cx).clear());
        let pane = cx.debug_bounds("Diff pane").unwrap();
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                assert_eq!(v.shown, [1, 2, 3]);
                let top = v.scroll.logical_scroll_top();
                let frames = v.scroll_frames.take().unwrap();
                assert!(!frames.is_empty());
                for frame in frames {
                    assert_eq!(
                        frame.item_ix, top.item_ix,
                        "intermediate frame {frame:?}, final {top:?}"
                    );
                    assert!((frame.offset_in_item - top.offset_in_item).abs() <= px(1.));
                }
                let ix = v.rows.iter().position(|r| *r == target).unwrap();
                let row = v.scroll.bounds_for_item(ix).unwrap();
                let header = px(crate::cards::HEADER_HEIGHT);
                match target {
                    Row::Header(_) => assert_eq!(row.top(), pane.top()),
                    Row::Code(..) => assert_eq!(row.top(), pane.top() + header),
                    _ => assert!((row.center().y - pane.center().y - header / 2.).abs() <= px(1.)),
                }
            })
        });
        click(cx, "tab-Unassigned");
    }
    click(cx, "tab-UI");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).scroll.logical_scroll_top().item_ix),
        0
    );
}

#[gpui::test]
fn escape_closes_only_the_innermost_menu(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    menu(cx, "sidebar-0");
    hover_add(cx);
    assert!(cx.debug_bounds("Group submenu").is_some());
    keyboard::press(cx, "escape");
    assert!(cx.update(|_, cx| view.read(cx).diff_menu.is_some()));
    keyboard::press(cx, "escape");
    assert!(cx.update(|_, cx| {
        let v = view.read(cx);
        v.diff_menu.is_none() && v.colors.show_focus
    }));
}

#[gpui::test]
fn context_menu_space_does_not_activate_the_return_target(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.update(|w, cx| w.focus(&view.read(cx).segment_focus[0]));
    menu(cx, "sidebar-0");
    keyboard::press(cx, "down");
    keyboard::press(cx, "space");
    cx.update(|w, cx| {
        let v = view.read(cx);
        assert!(v.diff_menu.is_none() && v.picker.is_none());
        assert!(v.segment_focus[0].is_focused(w) && v.colors.show_focus);
    });
}

pub(super) fn assert_tab_menu_layout(cx: &mut VisualTestContext) {
    let menu = cx.debug_bounds("Diff context menu").unwrap();
    assert_eq!(menu.size.width, px(192.));
    for selector in [
        "Context label Close",
        "Context label Close Others",
        "Context label Close All",
    ] {
        let label = cx.debug_bounds(selector).unwrap();
        // The label starts after the menu and row padding, with no icon slot.
        assert_eq!(label.left() - menu.left(), px(16.));
    }
}

#[gpui::test]
fn tab_menu_closes_groups_together_and_persists_the_survivor(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(4);
    let (data, view, cx) = open_view(&repo, app);
    for (target, name) in [("sidebar-0", "A"), ("sidebar-1", "B"), ("sidebar-2", "C")] {
        menu(cx, target);
        create(cx, name);
    }
    click(cx, "tab-A");
    menu(cx, "tab-B");
    assert_tab_menu_layout(cx);
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 1);
    click(cx, "Context Close");
    advance_animation(cx, 200);
    click(cx, "Cancel");
    assert_eq!(owners(cx, &view), [1, 2, 3, 0]);

    menu(cx, "tab-B");
    click(cx, "Context Close Others");
    advance_animation(cx, 200);
    assert_eq!(owners(cx, &view), [1, 2, 3, 0]);
    click(cx, "Close Others");
    assert_eq!(owners(cx, &view), [0, 2, 0, 0]);
    assert_eq!(cx.update(|_, cx| view.read(cx).groups.active()), 2);
    let (view, cx) = open_profile(data.path(), None, app);
    assert_eq!(owners(cx, &view), [0, 2, 0, 0]);
    menu(cx, "tab-B");
    click(cx, "Context Close Others");
    assert!(cx.debug_bounds("Context Close All").is_some());
    click(cx, "Context Close All");
    advance_animation(cx, 200);
    click(cx, "Close");
    assert_eq!(owners(cx, &view), [0; 4]);
    assert!(!cx.update(|_, cx| view.read(cx).groups.visible()));
}

#[gpui::test]
fn tab_menu_unassigned_skips_close_and_only_counts_named_groups(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(3);
    let (_data, view, cx) = open_view(&repo, app);
    menu(cx, "sidebar-0");
    create(cx, "A");
    menu(cx, "sidebar-1");
    create(cx, "B");
    menu(cx, "tab-A");
    click(cx, "Context Close Others");
    advance_animation(cx, 200);
    assert!(cx.debug_bounds("Close Others").is_some());
    keyboard::press(cx, "escape");
    assert_eq!(owners(cx, &view), [1, 2, 0]);

    menu(cx, "tab-Unassigned");
    click(cx, "Context Close");
    assert!(cx.debug_bounds("Context Close Others").is_some());
    keyboard::press(cx, "enter");
    advance_animation(cx, 200);
    assert_eq!(owners(cx, &view), [1, 2, 0]);
    click(cx, "Close All");
    assert_eq!(owners(cx, &view), [0; 3]);
}

#[gpui::test]
fn refresh_follows_worktree_groups_even_when_snapshots_match(app: &mut gpui::TestAppContext) {
    use crate::navigation::RefSide;

    for side in [RefSide::Source, RefSide::Target] {
        let repo = panels::comparison(1);
        let root = repo.path();
        let linked = tempfile::tempdir().unwrap();
        let first_path = linked.path().join("first");
        let second_path = linked.path().join("second");
        let first = first_path.to_str().unwrap();
        let second = second_path.to_str().unwrap();
        run(root, &["switch", "-q", "main"]);
        run(root, &["worktree", "add", "-q", first, "topic"]);
        fs::write(first_path.join("a.txt"), "a\n").unwrap();
        fs::write(first_path.join("b.txt"), "b\n").unwrap();

        let mut instance = app.new_app();
        let (_data, view, cx) = open_view(&repo, &mut instance);
        let send =
            |cx: &mut VisualTestContext, intent| automation::request(cx, &view, root, intent);
        let review = send(
            cx,
            Intent::Compare {
                source: "topic".into(),
                target: "topic".into(),
                direct: false,
                source_rev: (side == RefSide::Source).then(|| git::WORKTREE.into()),
                target_rev: (side == RefSide::Target).then(|| git::WORKTREE.into()),
            },
        );
        let page = send(cx, list(&review));
        let plan = json!([{"name":"First","files":["a.txt"]}]);
        assert_eq!(send(cx, apply(&page, plan))["status"], "saved");
        assert_eq!(owners(cx, &view), [1, 0]);

        let move_and_refresh = |cx: &mut VisualTestContext, from: &str, to: &str| {
            run(root, &["worktree", "move", from, to]);
            click(cx, "Refresh");
            let status = send(cx, Intent::Status);
            assert_eq!(status["source"], review["source"]);
            assert_eq!(status["target"], review["target"]);
            send(cx, list(&status))
        };
        let page = move_and_refresh(cx, first, second);
        assert_eq!(page["groups"], json!([]));
        assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 1]);
        let plan = json!([{"name":"Second","files":["b.txt"]}]);
        assert_eq!(send(cx, apply(&page, plan))["status"], "saved");

        let page = move_and_refresh(cx, second, first);
        assert_eq!(page["groups"][0]["name"], "First");
        assert_eq!(owners(cx, &view), [1, 0]);
        assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [1]);
        let page = move_and_refresh(cx, first, second);
        assert_eq!(page["groups"][0]["name"], "Second");
        assert_eq!(owners(cx, &view), [0, 1]);
        assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0]);
        instance.quit();
    }
}

#[gpui::test]
fn worktree_groups_reset_on_partial_commit_while_closed(app: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let root = repo.path();
    for name in ["first.txt", "second.txt", "third.txt"] {
        fs::write(root.join(name), "local\n").unwrap();
    }
    let mut first = app.new_app();
    let (data, view, cx) = open_view(&repo, &mut first);
    let send = |cx: &mut VisualTestContext, intent| automation::request(cx, &view, root, intent);
    let review = send(
        cx,
        Intent::Compare {
            source: "topic".into(),
            target: "topic".into(),
            direct: false,
            source_rev: Some(git::WORKTREE.into()),
            target_rev: None,
        },
    );
    let page = send(cx, list(&review));
    let plan = json!([{"name":"Local","files":["first.txt","second.txt"]}]);
    assert_eq!(send(cx, apply(&page, plan))["status"], "saved");
    advance_animation(cx, 200);
    click(cx, "tab-Local");
    fs::write(root.join("second.txt"), "more edits\n").unwrap();
    click(cx, "Refresh");
    assert_eq!(owners(cx, &view), [1, 1, 0]);
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 1]);
    first.quit();

    run(root, &["add", "first.txt"]);
    run(root, &["commit", "-qm", "just the first file"]);
    let (view, cx) = open_profile(data.path(), None, app);
    assert!(group_tabs(cx, &view).is_empty());
    assert_eq!(owners(cx, &view), [0, 0]);
    assert!(State::load(data.path()).unwrap().groups.is_empty());
    assert_eq!(cx.update(|_, cx| view.read(cx).shown.clone()), [0, 1]);
    let status = automation::request(cx, &view, root, Intent::Status);
    assert_eq!(status["source"]["revision"], "worktree");
    let page = automation::request(cx, &view, root, list(&status));
    assert_eq!(page["groups"], json!([]));
    assert!(
        page["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["group_id"].is_null())
    );
}

#[gpui::test]
fn branch_groups_survive_updates_while_away_from_the_review(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(2);
    let root = repo.path();
    let (_data, view, cx) = open_view(&repo, cx);
    let send = |cx: &mut VisualTestContext, intent| automation::request(cx, &view, root, intent);
    let compare = |source_rev| Intent::Compare {
        source: "topic".into(),
        target: "main".into(),
        direct: false,
        source_rev,
        target_rev: None,
    };
    menu(cx, "sidebar-0");
    create(cx, "Whole branch");
    let tip = revision_id(root, "topic");
    let pinned = send(cx, compare(Some(tip.clone())));
    assert!(group_tabs(cx, &view).is_empty());
    let page = send(cx, list(&pinned));
    assert_eq!(
        send(cx, apply(&page, json!([{"name":"Pinned","files":[1]}])))["status"],
        "saved"
    );

    fs::write(root.join("new.txt"), "new\n").unwrap();
    commit(root, "new work");
    let branch = send(cx, compare(None));
    assert_eq!(owners(cx, &view), [1, 0, 0]);
    assert_eq!(send(cx, list(&branch))["groups"][0]["name"], "Whole branch");
    let pinned = send(cx, compare(Some(tip)));
    assert_eq!(owners(cx, &view), [0, 1]);
    assert_eq!(send(cx, list(&pinned))["groups"][0]["name"], "Pinned");
}
