use super::*;
use crate::{
    theme::Swatch,
    viewer::{Page, Viewer},
};
use ColorSetting::{Accent, Background};
use gpui::{Entity, MouseButton, VisualTestContext, point, px};
use keyboard::press;

fn show_settings(view: &Entity<Viewer>, cx: &mut VisualTestContext) {
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    let row = cx.debug_bounds("Accent color Choose a swatch").unwrap();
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
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let bounds = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("Missing {name}"));
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
}

fn open_accent(cx: &mut VisualTestContext) {
    click(cx, "Accent color Choose a swatch");
    advance_animation(cx, 150);
}

#[gpui::test]
fn tab_reveals_color_options_and_stays_in_the_open_picker(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(gpui::size(px(1220.), px(540.)));
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_panel(Page::Settings, w, cx)));
    finish_transition(cx, crate::motion::PANEL_DURATION);
    cx.update(|w, cx| w.focus(&view.read(cx).setting_triggers[3].focus));
    cx.run_until_parked();
    let viewport = cx.debug_bounds("Settings options").unwrap();
    for (setting, choices) in [
        (
            Accent,
            [
                "Accent color Follow code theme",
                "Accent color Choose a swatch",
            ],
        ),
        (
            Background,
            [
                "Background color Follow code theme",
                "Background color Choose a swatch",
            ],
        ),
    ] {
        for choice in choices {
            press(cx, "tab");
            let row = cx.debug_bounds(choice).unwrap();
            assert!(row.top() >= viewport.top() && row.bottom() <= viewport.bottom());
        }
        press(cx, "enter");
        advance_animation(cx, 150);
        let picker = cx.update(|_, cx| {
            view.read(cx).color_pickers[setting as usize]
                .controls
                .clone()
        });
        assert!(cx.update(|w, _| picker[0].is_focused(w)));
        assert!(cx.debug_bounds("Focused hue check").is_some());
        for (key, index) in [
            ("shift-tab", 2),
            ("tab", 0),
            ("tab", 1),
            ("tab", 2),
            ("tab", 0),
        ] {
            press(cx, key);
            assert!(cx.update(|w, _| picker[index].is_focused(w)));
        }
        press(cx, "enter");
        cx.update(|w, cx| {
            let v = view.read(cx);
            assert!(v.open_swatches.is_none());
            assert!(v.color_pickers[setting as usize].focus.is_focused(w));
        });
    }
}

#[gpui::test]
fn picker_focus_styles_follow_tab_navigation_and_clear_on_drag(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_settings(&view, cx);
    open_accent(cx);
    let keyboard_focus =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).colors.show_focus);
    assert!(!keyboard_focus(cx));
    click(cx, "Lightness slider");
    assert!(!keyboard_focus(cx));
    press(cx, "shift-tab");
    assert!(cx.debug_bounds("Focused hue check").is_some());
    press(cx, "tab");
    assert!(keyboard_focus(cx));

    // Press directly on the current handle so neither focus nor the color changes.
    let track = cx.debug_bounds("Lightness slider").unwrap();
    cx.simulate_mouse_down(track.center(), MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(!keyboard_focus(cx));
    let end = point(track.right(), track.center().y);
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.run_until_parked();
    assert!(!keyboard_focus(cx));
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert!(!keyboard_focus(cx));
    press(cx, "tab");
    assert!(keyboard_focus(cx));
    click(cx, "Hue 36°");
    assert!(!keyboard_focus(cx));
}

#[gpui::test]
fn hue_ticks_follow_swatches_without_restarting_on_repeat_clicks(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_settings(&view, cx);
    open_accent(cx);
    let started = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let picker = &view.read(cx).color_pickers[Accent as usize];
            picker
                .hue_motion
                .frame("Hue 72°", true, cx.background_executor().now())
                .tick_started
        })
    };
    assert!(started(cx).is_none());
    click(cx, "Hue 36°");
    click(cx, "Hue 72°");
    let start = started(cx).unwrap();
    advance_animation(cx, 150);
    click(cx, "Hue 72°");
    assert_eq!(started(cx), Some(start));
    advance_animation(cx, 150);
    assert!(started(cx).is_none());
}

#[gpui::test]
fn hue_only_responds_to_horizontal_arrows(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    show_settings(&view, cx);
    open_accent(cx);
    click(cx, "Hue 36°");
    press(cx, "tab");
    press(cx, "shift-tab");
    for (key, expected) in [
        ("up", "Hue 36°"),
        ("down", "Hue 36°"),
        ("home", "Hue 36°"),
        ("end", "Hue 36°"),
        ("right", "Hue 72°"),
        ("left", "Hue 36°"),
    ] {
        press(cx, key);
        let check = cx.debug_bounds("Focused hue check").unwrap();
        assert!(
            cx.debug_bounds(expected).unwrap().contains(&check.center()),
            "{key}"
        );
    }
}

#[gpui::test]
fn zoomed_picker_scrolls_independently_and_reveals_focused_sliders(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_view(&repo, cx);
    cx.simulate_resize(gpui::size(px(850.), px(540.)));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            for _ in 0..6 {
                v.change_zoom(1, w, cx);
            }
        })
    });
    show_settings(&view, cx);
    open_accent(cx);
    let popup = cx.debug_bounds("Color picker").unwrap();
    assert!(popup.top() >= px(16.) && popup.bottom() <= px(524.));
    let settings = cx.update(|_, cx| view.read(cx).settings_scroll.clone());
    let offset = settings.offset();
    let slider = |cx: &mut VisualTestContext| cx.debug_bounds("Saturation slider").unwrap();
    assert!(slider(cx).bottom() > popup.bottom());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: popup.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(settings.offset(), offset);
    assert!(slider(cx).bottom() <= popup.bottom());
    click(cx, "Saturation slider");
    assert!(matches!(
        cx.update(|_, cx| view.read(cx).preview_colors().accent),
        ColorChoice::Hsl(Swatch { saturation: 5, .. })
    ));
    press(cx, "escape");
    open_accent(cx);
    assert!(slider(cx).bottom() > popup.bottom());
    press(cx, "shift-tab");
    assert!(slider(cx).bottom() <= popup.bottom());
    assert_eq!(settings.offset(), offset);
}

fn assert_preview_layout(cx: &mut VisualTestContext, zoom: crate::zoom::Zoom) {
    let popup = cx.debug_bounds("Color picker").unwrap();
    let label = cx.debug_bounds("Preview label").unwrap();
    let preview = cx.debug_bounds("Color preview").unwrap();
    let first = cx.debug_bounds("Hue 0°").unwrap();
    let second = cx.debug_bounds("Hue 36°").unwrap();
    let last = cx.debug_bounds("Hue 324°").unwrap();
    assert_eq!(first.left(), preview.left());
    assert_eq!(last.right(), preview.right());
    assert_eq!(second.left() - first.right(), zoom.px(2.));
    assert_eq!(label.left(), preview.left());
    assert_eq!(preview.top() - label.bottom(), zoom.px(6.));
    assert_eq!(preview.left() - popup.left(), zoom.px(16.));
    assert_eq!(popup.right() - preview.right(), zoom.px(16.));
    assert_eq!(first.top() - preview.bottom(), zoom.px(12.));
}

fn assert_button_preview(cx: &mut VisualTestContext, zoom: crate::zoom::Zoom) {
    assert!(cx.debug_bounds("Preview file tree").is_none());
    let preview = cx.debug_bounds("Color preview").unwrap();
    let note = cx.debug_bounds("Note preview").unwrap();
    let done = cx.debug_bounds("Done preview").unwrap();
    let add = cx.debug_bounds("Note preview icon").unwrap();
    let check = cx.debug_bounds("Done preview icon").unwrap();
    assert_eq!(preview.size.height, zoom.px(60.));
    assert!(preview.left() < note.left() && done.right() < preview.right());
    assert_eq!(done.left() - note.right(), zoom.px(14.));
    assert_eq!(note.top(), done.top());
    assert_eq!(note.size.height, zoom.px(32.));
    assert_eq!(done.size.height, note.size.height);
    assert_eq!(add.left() - note.left(), zoom.px(14.));
    assert_eq!(done.right() - check.right(), zoom.px(14.));
    assert_eq!(add.top() - note.top(), zoom.px(8.));
    assert_eq!(check.top(), add.top());
}

fn assert_workspace_preview(cx: &mut VisualTestContext, zoom: crate::zoom::Zoom) {
    assert!(cx.debug_bounds("Note preview").is_none());
    assert!(cx.debug_bounds("Done preview").is_none());
    let preview = cx.debug_bounds("Color preview").unwrap();
    let tree = cx.debug_bounds("Preview file tree").unwrap();
    let file = cx.debug_bounds("Preview file icon").unwrap();
    let editor = cx.debug_bounds("Preview editor").unwrap();
    assert_eq!(preview.size.height, zoom.px(80.));
    assert_eq!(tree.intersect(&preview), tree);
    assert_eq!(file.intersect(&tree), file);
    assert_eq!(file.size, gpui::size(zoom.px(12.), zoom.px(12.)));
    assert_eq!(tree.right(), editor.left());
    assert_eq!(editor.intersect(&preview), editor);
    assert_eq!(editor.size.height, zoom.px(3. * 18.));
}

#[gpui::test]
fn previews_fit_and_leave_the_picker_in_control(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    // Separate windows keep GPUI's retained debug bounds from mixing the previews.
    for (setting, trigger) in [
        (Accent, "Accent color Choose a swatch"),
        (Background, "Background color Choose a swatch"),
    ] {
        let (_data, view, cx) = open_view(&repo, cx);
        for (theme, steps) in [("GitHub Light", 0), ("GitHub Dark", 6)] {
            let zoom = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.state.theme = theme.into();
                    v.set_theme(w, cx);
                    for _ in 0..steps {
                        v.change_zoom(1, w, cx);
                    }
                    v.state.zoom
                })
            });
            cx.simulate_resize(gpui::size(zoom.px(850.), zoom.px(540.)));
            show_settings(&view, cx);
            click(cx, trigger);
            advance_animation(cx, 150);
            let row = cx.debug_bounds(trigger).unwrap();
            let popup = cx.debug_bounds("Color picker").unwrap();
            assert_eq!((popup.left(), popup.right()), (row.left(), row.right()));
            assert_preview_layout(cx, zoom);
            let samples = match setting {
                Accent => {
                    assert_button_preview(cx, zoom);
                    ["Note preview", "Done preview"]
                }
                Background => {
                    assert_workspace_preview(cx, zoom);
                    ["Preview file icon", "Preview editor"]
                }
            };
            for sample in samples {
                click(cx, sample);
                cx.update(|w, cx| {
                    let v = view.read(cx);
                    assert!(v.open_swatches.is_some_and(|edit| edit.setting == setting));
                    assert_eq!(v.preview_colors()[setting], ColorChoice::Theme);
                    assert!(v.draft.is_none());
                    assert!(v.color_pickers[setting as usize].controls[0].is_focused(w));
                });
            }
            let original = cx.update(|_, cx| view.read(cx).colors);
            click(cx, "Lightness slider");
            let live = cx.update(|_, cx| view.read(cx).colors);
            match setting {
                Accent => assert_ne!(original.accent_fill, live.accent_fill),
                Background => {
                    assert_ne!(original.panel, live.panel);
                    assert_ne!(original.bg, live.bg);
                }
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            let restored = cx.update(|_, cx| view.read(cx).colors);
            assert_eq!(restored.panel, original.panel);
            assert_eq!(restored.bg, original.bg);
            assert_eq!(restored.accent_fill, original.accent_fill);
        }
    }
}

#[gpui::test]
fn preview_does_not_save_until_dismissed(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    show_settings(&view, cx);
    let original = cx.update(|_, cx| view.read(cx).colors.accent);
    open_accent(cx);
    let current =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).preview_colors().accent);
    assert_eq!(current(cx), ColorChoice::Theme);
    let preview = cx.debug_bounds("Color preview").unwrap();
    let first = cx.debug_bounds("Hue 0°").unwrap();
    let last = cx.debug_bounds("Hue 324°").unwrap();
    assert_eq!(preview.size.height, px(60.));
    assert!(preview.bottom() < first.top());
    assert_eq!(first.top(), last.top());
    assert!((first.size.width - first.size.height).abs() <= px(1.));
    click(cx, "Hue 36°");
    let track = cx.debug_bounds("Lightness slider").unwrap();
    assert_eq!(track.size.height, px(48.));
    cx.simulate_mouse_down(track.center(), MouseButton::Left, Default::default());
    cx.run_until_parked();
    for stop in 0..=10 {
        let x = track.left() + px(8.) + (track.size.width - px(16.)) * (stop as f32 / 10.);
        cx.simulate_mouse_move(
            point(x, track.center().y),
            Some(MouseButton::Left),
            Default::default(),
        );
        cx.run_until_parked();
        assert!(
            matches!(current(cx), ColorChoice::Hsl(Swatch { hue: 1, lightness, .. }) if lightness == stop),
            "stop {stop}: {:?}",
            current(cx)
        );
    }
    cx.simulate_mouse_up(
        point(track.right(), track.center().y),
        MouseButton::Left,
        Default::default(),
    );
    click(cx, "Lightness slider");
    click(cx, "Saturation slider");
    let orange = ColorChoice::Hsl(Swatch {
        hue: 1,
        lightness: 5,
        saturation: 5,
    });
    assert_eq!(current(cx), orange);
    assert_ne!(cx.update(|_, cx| view.read(cx).colors.accent), original);
    cx.update(|_, cx| view.update(cx, |v, _| v.save()));
    assert_eq!(
        State::load(data.path()).unwrap().interface_colors.accent,
        ColorChoice::Theme
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(current(cx), ColorChoice::Theme);
    assert!(cx.update(|w, cx| view.read(cx).color_pickers[0].focus.is_focused(w)));
    assert_eq!(cx.update(|_, cx| view.read(cx).colors.accent), original);

    open_accent(cx);
    click(cx, "Hue 36°");
    click(cx, "Lightness slider");
    click(cx, "Saturation slider");
    let outside = cx.debug_bounds("Color picker").unwrap().origin - point(px(5.), px(5.));
    cx.simulate_click(outside, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).open_swatches.is_none()));
    assert_eq!(
        State::load(data.path()).unwrap().interface_colors.accent,
        orange
    );
}

#[gpui::test]
fn opening_the_picker_preserves_exact_legacy_colors(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (data, view, cx) = open_view(&repo, cx);
    show_settings(&view, cx);
    for choice in [ColorChoice::Custom(0x737373), ColorChoice::Lilac] {
        cx.update(|w, cx| view.update(cx, |v, cx| v.select_color(Accent, choice, w, cx)));
        cx.run_until_parked();
        click(cx, "Accent color Follow code theme");
        open_accent(cx);
        assert_eq!(
            cx.update(|_, cx| view.read(cx).preview_colors().accent),
            choice
        );
        click(cx, "Accent color Choose a swatch");
        assert_eq!(
            State::load(data.path()).unwrap().interface_colors.accent,
            choice
        );
    }
}

#[gpui::test]
fn theme_round_trip_remembers_each_setting_and_hidden_channels(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let data = tempfile::tempdir().unwrap();
    let neutral = Swatch {
        hue: 6,
        lightness: 5,
        saturation: 0,
    };
    let dark = Swatch {
        hue: 8,
        lightness: 0,
        saturation: 7,
    };
    let colors = InterfaceColors {
        accent: ColorChoice::Hsl(neutral),
        background: ColorChoice::Hsl(dark),
    };
    State {
        preferences: crate::store::Preferences {
            repo: repo.path().to_owned(),
            interface_colors: colors,
            ..Default::default()
        },
        ..Default::default()
    }
    .save(data.path())
    .unwrap();
    {
        let (view, cx) = open_profile(data.path(), None, cx);
        show_settings(&view, cx);
        click(cx, "Accent color Follow code theme");
        click(cx, "Background color Follow code theme");
        click(cx, "Background color Follow code theme");
        let saved = State::load(data.path()).unwrap();
        assert_eq!(saved.interface_colors, InterfaceColors::default());
        assert_eq!(saved.remembered_colors, colors);
    }
    let (view, cx) = open_profile(data.path(), None, cx);
    show_settings(&view, cx);
    for (setting, trigger) in [
        (Accent, "Accent color Choose a swatch"),
        (Background, "Background color Choose a swatch"),
    ] {
        click(cx, trigger);
        advance_animation(cx, 150);
        assert_eq!(
            State::load(data.path()).unwrap().interface_colors[setting],
            colors[setting]
        );
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        assert_ne!(
            cx.update(|_, cx| view.read(cx).preview_colors()[setting]),
            colors[setting]
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, cx| view.read(cx).preview_colors()[setting]),
            colors[setting]
        );
    }
    open_accent(cx);
    for key in ["tab", "tab", "right"] {
        press(cx, key);
    }
    let expected = ColorChoice::Hsl(Swatch {
        saturation: 1,
        ..neutral
    });
    assert_eq!(
        cx.update(|_, cx| view.read(cx).preview_colors().accent),
        expected
    );
    press(cx, "enter");
    assert!(cx.update(|_, cx| view.read(cx).open_swatches.is_none()));
    let saved = State::load(data.path()).unwrap();
    assert_eq!(
        saved.interface_colors,
        InterfaceColors {
            accent: expected,
            ..colors
        }
    );
}

#[test]
fn nearest_color_wraps_red_and_preserves_all_visible_steps() {
    assert_eq!(Swatch::nearest(0xff0001).hue, 0);
    for hue in 0..10 {
        for saturation in 1..=10 {
            for lightness in 1..=9 {
                let swatch = Swatch {
                    hue,
                    saturation,
                    lightness,
                };
                assert_eq!(Swatch::nearest(swatch.rgb()), swatch);
            }
            for (lightness, expected) in [(0, 0), (10, 0xffffff)] {
                let swatch = Swatch {
                    hue,
                    saturation,
                    lightness,
                };
                assert_eq!(swatch.rgb(), expected);
                assert_eq!(
                    serde_json::from_str::<Swatch>(&serde_json::to_string(&swatch).unwrap())
                        .unwrap(),
                    swatch
                );
            }
        }
    }
}
