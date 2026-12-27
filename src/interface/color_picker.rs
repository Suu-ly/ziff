use super::*;
use crate::file_icons;
use crate::shortcuts::ColorPickerTab;
use crate::theme::{Swatch, color_rgb, contrasting_ink};
use selection_scroll::DragCapture;
use std::rc::Rc;
use std::sync::LazyLock;

const HUE_SIZE: f32 = 28.;
const PICKER_RADIUS: f32 = 16.;

fn hue_corners(hue: u8, progress: f32) -> (Rems, Rems) {
    let full = dp(HUE_SIZE / 2.);
    let inner = group_corner(HUE_SIZE / 2., progress);
    (
        if hue == 0 { full } else { inner },
        if hue + 1 == Swatch::HUES { full } else { inner },
    )
}

#[derive(Clone, Copy)]
enum Control {
    Hue,
    Lightness,
    Saturation,
}

impl Control {
    fn label(self) -> &'static str {
        match self {
            Self::Hue => "Hue",
            Self::Lightness => "Lightness",
            Self::Saturation => "Saturation",
        }
    }

    fn value(self, color: Swatch) -> u8 {
        match self {
            Self::Hue => color.hue,
            Self::Lightness => color.lightness,
            Self::Saturation => color.saturation,
        }
    }

    fn change(self, mut color: Swatch, value: u8) -> Swatch {
        match self {
            Self::Hue => color.hue = value,
            Self::Lightness => color.lightness = value,
            Self::Saturation => color.saturation = value,
        }
        color
    }

    fn key(self, color: Swatch, key: &str) -> Option<Swatch> {
        let last = match self {
            Self::Hue if !matches!(key, "left" | "right") => return None,
            Self::Hue => Swatch::HUES - 1,
            _ => Swatch::MAX,
        };
        let value = self.value(color);
        let next = match key {
            "left" | "down" => value.saturating_sub(1),
            "right" | "up" => (value + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return None,
        };
        Some(self.change(color, next))
    }
}

impl Viewer {
    pub(super) fn swatch_popup(
        &self,
        setting: ColorSetting,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let anchor = self.color_pickers[setting as usize].bounds.clone();
        let view = cx.entity();
        let entrance = self.entrance(("color-entry", setting as usize), w, cx);
        // Leave the same vertical margins as Placement::Control, including during entry.
        let height = (w.viewport_size().height - self.state.zoom.px(16.)) * entrance.scale;
        let panel = self.swatches(setting, w, cx).max_h(height);
        entrance.place(move |w, cx| {
            if let Some(trigger) = anchor.get() {
                let width = trigger.size.width * entrance.scale;
                return Some((panel.w(width), Placement::Control(trigger)));
            }
            w.defer(cx, move |_, cx| {
                view.update(cx, |v, cx| {
                    if v.open_swatches.is_some_and(|e| e.setting == setting) {
                        v.commit_swatches();
                        cx.notify();
                    }
                })
            });
            None
        })
    }

    pub(super) fn swatches(
        &self,
        setting: ColorSetting,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors.for_dialog();
        let picker = &self.color_pickers[setting as usize];
        let keyboard_focus = self.open_swatches.is_some_and(|edit| edit.keyboard_focus);
        let color = self.picker_swatch(setting, self.preview_colors()[setting]);
        let controls = [Control::Hue, Control::Lightness, Control::Saturation];
        let content = column()
            .flex_shrink_0()
            .px_4()
            .pt(dp(14.))
            .pb(dp(8.))
            .child(
                picker_label("Preview", p)
                    .mb(dp(6.))
                    .debug_selector(|| "Preview label".into()),
            )
            .child(match setting {
                ColorSetting::Accent => button_preview(self.colors),
                ColorSetting::Background => workspace_preview(self.colors, &self.state.code_font),
            })
            .children(
                controls
                    .into_iter()
                    .zip(&picker.controls)
                    .map(|(control, focus)| {
                        PickerControl {
                            control,
                            color,
                            palette: p,
                            focus: focus.clone(),
                            tab_focused: keyboard_focus && focus.is_focused(w),
                        }
                        .render(&picker.hue_motion, cx)
                        .when(keyboard_focus, |row| {
                            row.child(reveal_focus(focus, &picker.scroll))
                        })
                    }),
            );
        column()
            .id(("color-picker", setting as usize))
            .relative()
            .key_context("ColorPicker")
            .on_action(cx.listener(move |v, action: &ColorPickerTab, w, _| {
                let controls = &v.color_pickers[setting as usize].controls;
                if let Some(index) = controls.iter().position(|handle| handle.is_focused(w))
                    && let Some(edit) = &mut v.open_swatches
                {
                    edit.keyboard_focus = true;
                    w.focus(&controls[action.0.step(index, controls.len())]);
                }
            }))
            // GPUI activates focused buttons on key-up. Keep focus here until then
            // so the same Enter cannot activate the trigger and reopen the picker.
            .on_key_up(cx.listener(|v, e: &KeyUpEvent, w, cx| {
                if e.keystroke.key == "enter"
                    && e.keystroke.modifiers == Modifiers::default()
                    && let Some(setting) = v.commit_swatches()
                {
                    w.focus(&v.color_pickers[setting as usize].focus);
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .debug_selector(|| "Color picker".into())
            .occlude()
            .shadow(Elevation::Menu.shadows(self.state.zoom))
            .on_mouse_down_out(cx.listener(move |v, event: &MouseDownEvent, _, cx| {
                if !v.color_pickers[setting as usize]
                    .bounds
                    .get()
                    .is_some_and(|row| row.contains(&event.position))
                {
                    v.commit_swatches();
                    cx.notify();
                }
            }))
            .rounded(dp(PICKER_RADIUS))
            .bg(rgb(p.surface(Surface::Dialog)))
            .child(
                column()
                    .id("color-picker-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&picker.scroll)
                    .child(content),
            )
            .child(TrackStyle::Rounded(PICKER_RADIUS).scrollbar(
                "color-picker-bar",
                &picker.scroll,
                p,
            ))
    }
}

fn picker_label(text: &'static str, p: Palette) -> Div {
    row()
        .h(dp(18.))
        .text_size(dp(13.))
        .text_color(rgb(p.dim))
        .child(text)
}

// The samples use the live window palette, including its contrast adjustments.
// Plain rows keep them out of the tab order and leave clicks inside the picker inert.
fn workspace_preview(p: Palette, code_font: &str) -> Div {
    row()
        .debug_selector(|| "Color preview".into())
        .w_full()
        .h(dp(80.))
        .rounded(dp(9.))
        .border(p.border_width)
        .border_color(rgb(p.border))
        .bg(rgb(p.bg))
        .child(preview_tree(p))
        .child(preview_editor(p, code_font))
}

fn preview_tree(p: Palette) -> Div {
    let name = "main.rs";
    let folder = row()
        .h(dp(22.))
        .gap(dp(4.))
        .text_color(rgb(p.dim))
        .child(Symbol::FolderOpen.icon(p.dim))
        .child("src");
    let file = row()
        .h(dp(22.))
        .ml(dp(8.))
        .border_l(p.border_width)
        .border_color(rgb(p.tree_guide()))
        .pl(dp(12.))
        .gap(dp(6.))
        .text_color(rgb(p.text))
        .child(
            file_icons::image(file_icons::filename_icon(name, p.dark), 12.)
                .debug_selector(|| "Preview file icon".into()),
        )
        .child(name);
    column()
        .debug_selector(|| "Preview file tree".into())
        .w(relative(0.37))
        .h_full()
        .justify_center()
        .pl(dp(8.))
        .rounded_l(dp(8.))
        .bg(rgb(p.panel))
        .text_size(dp(12.))
        .child(folder)
        .child(file)
}

fn preview_editor(p: Palette, code_font: &str) -> Div {
    static SAMPLE: LazyLock<Vec<crate::git::Line>> = LazyLock::new(|| {
        crate::syntax::highlight_snippet("fn main() {\n  greet(\"Ada\");\n}", "rust")
    });
    column()
        .debug_selector(|| "Preview editor".into())
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .font_family(code_font.to_owned())
        .text_size(dp(12.))
        .line_height(dp(18.))
        .text_color(rgb(p.code_text))
        .whitespace_nowrap()
        .children(SAMPLE.iter().enumerate().map(|(index, line)| {
            let number = div()
                .w(dp(24.))
                .text_right()
                .text_color(rgb(p.code_dim))
                .child((index + 1).to_string());
            let highlights = line
                .tokens
                .iter()
                .map(|(range, kind)| (range.clone(), p.token_style(*kind)));
            row()
                .gap(dp(12.))
                .child(number)
                .child(StyledText::new(line.text.clone()).with_highlights(highlights))
        }))
}

fn button_preview(p: Palette) -> Div {
    let note = sample_button(p.accent_fill, p.on_accent)
        .debug_selector(|| "Note preview".into())
        .child(
            Symbol::AddNote
                .icon(p.on_accent)
                .debug_selector(|| "Note preview icon".into()),
        )
        .child("Note")
        .when_some(p.accent_outline(p.panel), |button, ink| {
            button.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border(p.border_width)
                    .border_color(rgb(ink)),
            )
        });
    let done = sample_button(p.tint, p.accent)
        .debug_selector(|| "Done preview".into())
        .child("Done")
        .child(
            Symbol::Check
                .icon(p.accent)
                .debug_selector(|| "Done preview icon".into()),
        );
    row()
        .debug_selector(|| "Color preview".into())
        .w_full()
        .h(dp(60.))
        .justify_center()
        .gap(dp(14.))
        .rounded(dp(9.))
        .bg(rgb(p.panel))
        .child(note)
        .child(done)
}

fn sample_button(fill: u32, ink: u32) -> Div {
    row()
        .relative()
        .flex_shrink_0()
        .rounded_full()
        .px(dp(14.))
        .py(dp(8.))
        .gap(dp(7.))
        .text_size(dp(12.))
        .line_height(dp(16.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(fill))
        .text_color(rgb(ink))
}

struct PickerControl {
    control: Control,
    color: Swatch,
    palette: Palette,
    focus: FocusHandle,
    tab_focused: bool,
}

impl PickerControl {
    fn render(
        self,
        hue_motion: &crate::motion::ChoiceMotion,
        cx: &Context<Viewer>,
    ) -> Stateful<Div> {
        let Self {
            control,
            color,
            ref focus,
            ..
        } = self;
        let content = match control {
            Control::Hue => self.hue_row(hue_motion, cx),
            _ => self.slider(cx),
        };
        content
            .id(control.label())
            .track_focus(focus)
            // A drag can start on an already focused handle without changing its value.
            .capture_any_mouse_down(cx.listener(|v, _, _, cx| {
                if let Some(edit) = &mut v.open_swatches
                    && edit.keyboard_focus
                {
                    edit.keyboard_focus = false;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.modifiers != Modifiers::default() {
                    return;
                }
                let Some(next) = control.key(color, &e.keystroke.key) else {
                    return;
                };
                v.preview_swatch(next, w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }))
    }

    fn hue_row(&self, motion: &crate::motion::ChoiceMotion, cx: &Context<Viewer>) -> Div {
        let Self {
            color,
            palette: p,
            ref focus,
            ..
        } = *self;
        row()
            .w_full()
            .mt(dp(12.))
            .mb(dp(16.))
            .gap(dp(SETTINGS_OPTION_GAP))
            .children((0..Swatch::HUES).map(|hue| {
                let focus = focus.clone();
                let name = Swatch::hue_label(hue);
                let selected = color.hue == hue;
                let (left, right) = hue_corners(hue, motion.progress(&name, selected));
                let sample = color_rgb(hsla(hue as f32 / Swatch::HUES as f32, 0.8, 0.53, 1.));
                row()
                    .id(("hue", hue as usize))
                    .justify_center()
                    .cursor_pointer()
                    .debug_selector(|| name)
                    .flex_1()
                    .min_w_0()
                    .h(dp(HUE_SIZE))
                    .rounded_l(left)
                    .rounded_r(right)
                    .bg(rgb(sample))
                    .border(p.border_width)
                    .border_color(p.swatch_border())
                    .hover(move |s| s.border_color(rgb(p.strong_outline())))
                    .when(selected, |r| {
                        let check = Symbol::Check
                            .icon(contrasting_ink(sample))
                            .when(self.tab_focused, |icon| {
                                icon.debug_selector(|| "Focused hue check".into())
                            });
                        r.when(self.tab_focused, |r| {
                            r.border_color(rgb(p.strong_outline()))
                        })
                        .child(check)
                    })
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.preview_swatch(Swatch { hue, ..color }, w, cx);
                        w.focus(&focus);
                    }))
            }))
    }

    fn slider(&self, cx: &Context<Viewer>) -> Div {
        let Self {
            control,
            color,
            palette: p,
            ..
        } = *self;
        let focus = self.focus.clone();
        let tab_focused = self.tab_focused;
        let level = control.value(color);
        let update = cx.listener(move |v, level: &u8, w, cx| {
            v.preview_swatch(control.change(color, *level), w, cx);
        });
        let surface = canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hit, w, cx| {
                let track = Track {
                    bounds,
                    unit: w.rem_size() / 16.,
                    focused: tab_focused,
                };
                track.paint(level, p, w);
                let drag = w.use_keyed_state(("slider-drag", control as usize), cx, |w, cx| {
                    DragCapture::new(&focus, w, cx)
                });
                w.set_cursor_style(CursorStyle::PointingHand, &hit);
                let update = Rc::new(update);
                let moving = update.clone();
                drag.read(cx).listen(w, move |position, w, cx| {
                    moving(&track.level(position.x), w, cx);
                    cx.stop_propagation();
                });
                w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(w) {
                        w.focus(&focus);
                        drag.read(cx).start();
                        update(&track.level(e.position.x), w, cx);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .w_full()
        .h(dp(48.));
        column()
            .w_full()
            .when(matches!(control, Control::Saturation), |r| r.mt(dp(5.)))
            .child(
                picker_label(control.label(), p).justify_between().child(
                    div()
                        .text_color(rgb(p.text))
                        .child(format!("{}%", level * 10)),
                ),
            )
            .child(
                div()
                    .w_full()
                    .debug_selector(move || format!("{} slider", control.label()))
                    .child(surface),
            )
    }
}

#[derive(Clone, Copy)]
struct Track {
    bounds: Bounds<Pixels>,
    unit: Pixels,
    focused: bool,
}

impl Track {
    fn x(self, level: u8) -> Pixels {
        let inset = self.unit * 8.;
        self.bounds.left()
            + inset
            + (self.bounds.size.width - inset * 2.) * (level as f32 / Swatch::MAX as f32)
    }

    fn level(self, x: Pixels) -> u8 {
        let fraction = (x - self.x(0)) / (self.x(Swatch::MAX) - self.x(0));
        (fraction.clamp(0., 1.) * Swatch::MAX as f32).round() as u8
    }

    fn grip(self, level: u8) -> Bounds<Pixels> {
        Bounds::centered_at(
            point(self.x(level), self.bounds.center().y),
            size(self.unit * 4., self.unit * 32.),
        )
    }

    fn focus_ring(self, grip: Bounds<Pixels>, accent: u32, width: Pixels) -> Option<PaintQuad> {
        self.focused.then(|| {
            // GPUI draws borders inward. Keep the inner edge 6 px from the grip.
            let ring = grip.dilate(self.unit * 6. + width);
            outline(ring, rgb(accent), BorderStyle::default())
                .border_widths(width)
                .corner_radii(ring.size.width * 0.5)
        })
    }

    fn paint(self, level: u8, p: Palette, w: &mut Window) {
        let active = p.accent;
        let inactive = p.inactive_slider_track();
        let center = self.bounds.center().y;
        let outer = self.unit * 8.;
        let inner = self.unit * 2.;
        let grip = self.grip(level);
        let ring = self.focus_ring(grip, p.focus_ring(), p.border_width);
        // Leave a small break between the ring and the same-colored active track.
        let gap = ring.as_ref().map_or_else(
            || grip.dilate(self.unit * 6.),
            |ring| ring.bounds.dilate(self.unit * 2.),
        );
        let mut segment = |left, right, start, end, color| {
            let bounds =
                Bounds::from_corners(point(left, center - outer), point(right, center + outer));
            w.paint_quad(fill(bounds, rgb(color)).corner_radii(Corners {
                top_left: start,
                bottom_left: start,
                top_right: end,
                bottom_right: end,
            }));
        };
        if level > 0 {
            segment(self.bounds.left(), gap.left(), outer, inner, active);
        }
        if level < Swatch::MAX {
            segment(gap.right(), self.bounds.right(), inner, outer, inactive);
        }
        for stop in 0..=Swatch::MAX {
            if stop == level {
                continue;
            }
            let dot = Bounds::centered_at(
                point(self.x(stop), center),
                size(self.unit * 4., self.unit * 4.),
            );
            w.paint_quad(
                fill(dot, rgb(if stop < level { inactive } else { active })).corner_radii(inner),
            );
        }
        if let Some(ring) = ring {
            w.paint_quad(ring);
        }
        w.paint_quad(fill(grip, rgb(active)).corner_radii(inner));
    }
}

#[cfg(test)]
mod tests {
    use super::{Swatch, Track, dp, hue_corners};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn hue_selection_rounds_inner_corners_and_keeps_the_outer_ends_round() {
        let full = dp(14.);
        for (progress, inner) in [(0., dp(8.)), (0.5, dp(11.)), (1., full)] {
            assert_eq!(hue_corners(0, progress), (full, inner));
            assert_eq!(hue_corners(1, progress), (inner, inner));
            assert_eq!(hue_corners(Swatch::HUES - 1, progress), (inner, full));
        }
    }

    #[test]
    fn focus_ring_follows_the_grip_with_six_pixels_of_clearance() {
        for scale in [0.75, 1., 1.25, 2.] {
            let unit = px(scale);
            let track = Track {
                bounds: Bounds::new(point(px(20.), px(30.)), size(unit * 284., unit * 48.)),
                unit,
                focused: true,
            };
            for level in 0..=Swatch::MAX {
                let grip = track.grip(level);
                let ring = track.focus_ring(grip, 0x0969da, px(1.)).unwrap();
                assert_eq!(
                    ring.bounds.inset(ring.border_widths.left),
                    grip.dilate(unit * 6.)
                );
                assert_eq!(
                    ring.bounds.intersect(&track.bounds).size.height,
                    ring.bounds.size.height
                );
            }
            let unfocused = Track {
                focused: false,
                ..track
            };
            assert!(
                unfocused
                    .focus_ring(track.grip(5), 0x0969da, px(1.))
                    .is_none()
            );
        }
    }
}
