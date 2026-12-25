use super::*;
use crate::search::Flag;

const EDITABLE_WIDTH: f32 = 64.;
const FIELD_PADDING: f32 = 8.;
const QUERY_BORDER: f32 = 1.;
const QUERY_PADDING: f32 = 2.;
const OPTIONS: [(&str, Flag); 3] = [
    ("Match Case", Flag::Case),
    ("Whole Word", Flag::Word),
    ("Regex", Flag::Regex),
];
const OPTION_SIZE: f32 = 28.;
const OPTION_ICON_SIZE: u8 = 12;
const OPTION_GAP: f32 = 2.;
const OPTIONS_WIDTH: f32 =
    OPTIONS.len() as f32 * OPTION_SIZE + (OPTIONS.len() - 1) as f32 * OPTION_GAP;
const ARROW_SIZE: f32 = 22.;
const GAP: f32 = 4.;
const PANEL_PADDING: f32 = 6.;
const FIELD_WIDTH: f32 = EDITABLE_WIDTH + 2. * FIELD_PADDING;

// The centered icon's leftmost path starts at x=3 of 24, with half of
// the 1.5 dp stroke extending to the left.
const MATCH_CASE_INSET: f32 =
    (OPTION_SIZE - OPTION_ICON_SIZE as f32) / 2. + 3. / 24. * OPTION_ICON_SIZE as f32 - 0.75;

// Tabler's 24-unit viewBox has 0.48 units of left whitespace after the
// 12 px asset's stroke adjustment. Move only the paint, keeping the text gap.
pub(crate) const TRIANGLE_INSET: f32 = 0.48 / 24. * 12.;

fn query_frame(p: Palette, focused: bool) -> Div {
    row()
        .debug_selector(|| "Find query field".into())
        .min_w_0()
        .flex_1()
        .min_h(dp(28.))
        .rounded(dp(14.))
        .bg(rgb(p.surface(Surface::INPUT)))
        .border(dp(QUERY_BORDER))
        .border_color(rgb(p.input_border(focused)))
        .p(dp(QUERY_PADDING))
}

impl Viewer {
    pub(super) fn minimum_find_width(&self, w: &Window) -> Pixels {
        // Reserve both navigation arrows before typing to avoid moving the
        // panel on the first keystroke. Measure enough digits for the last hit.
        let zoom = self.state.zoom;
        let count = if self.hits.truncated {
            "10,000/10,000+".to_owned()
        } else {
            format!("{0}/{0}", self.hits.len())
        };
        let mut run = w.text_style().to_run(count.len());
        run.font.family = self.state.interface_font.family().into();
        let counter = w
            .text_system()
            .shape_line(count.into(), zoom.px(12.), &[run], None)
            .width
            .ceil();
        let controls = OPTIONS_WIDTH + OPTION_SIZE + 2. * (GAP + PANEL_PADDING);
        let query = FIELD_WIDTH + 2. * (QUERY_BORDER + QUERY_PADDING + ARROW_SIZE + GAP);
        zoom.px(controls + query) + counter.max(zoom.px(64.))
    }

    pub(super) fn floating_find(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors.for_dialog();
        let value = self.ui.find.read(cx).value();
        let message = |severity, text| {
            let shift = point(-self.state.zoom.px(TRIANGLE_INSET), px(0.));
            notice(severity, text, p, Some(Transformation::translate(shift)))
                .pl(dp(MATCH_CASE_INSET))
        };
        let options = row()
            .debug_selector(|| "Find options".into())
            .flex_shrink_0()
            .gap(dp(OPTION_GAP))
            .children(
                OPTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, flag))| {
                        let selected = self.search_options.enabled(flag);
                        let inner = group_corner(14., self.choices.progress(title, selected));
                        let color = p.control_text(selected);
                        let glyph = match flag {
                            Flag::Case => Symbol::LetterCase,
                            Flag::Word => Symbol::LetterSpacing,
                            Flag::Regex => Symbol::Regex,
                        }
                        .icon_at(color, OPTION_ICON_SIZE)
                        .debug_selector(move || format!("{title} icon"));
                        filled_dialog_control(title, selected, p)
                            .size(dp(OPTION_SIZE))
                            .rounded_l(if index == 0 { dp(14.) } else { inner })
                            .rounded_r(if index + 1 == OPTIONS.len() {
                                dp(14.)
                            } else {
                                inner
                            })
                            .debug_selector(move || title.into())
                            .child(glyph)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(title).build(w, cx)
                            })
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.search_options.toggle(flag);
                                v.choices.toggle(title, v.search_options.enabled(flag));
                                v.search(&v.ui.find.read(cx).value(), true, cx);
                                v.ui.find.update(cx, |s, cx| s.focus(w, cx));
                            }))
                    }),
            );
        let count = if self.hits.is_empty() {
            0
        } else {
            self.hit + 1
        };
        let focused = self.ui.find.read(cx).focus_handle(cx).is_focused(w);
        let query = query_frame(p, focused)
            .child(selection_scroll::ScrollableInput {
                field: self.ui.find.clone(),
                colors: p,
                frame: selection_scroll::InputFrame::Find {
                    min_width: dp(FIELD_WIDTH),
                    padding: dp(FIELD_PADDING),
                },
            })
            .when(!value.is_empty(), |s| {
                s.child(
                    row()
                        .min_w_0()
                        .gap(dp(GAP))
                        .child(
                            div()
                                .when(self.search_pending, |d| d.child(spinner(p.dim, 12)))
                                .when(!self.search_pending, |d| {
                                    d.child(label(
                                        if self.hits.truncated {
                                            format!("{count}/10,000+")
                                        } else {
                                            format!("{count}/{}", self.hits.len())
                                        },
                                        p.dim,
                                    ))
                                })
                                .min_w_0()
                                .truncate()
                                .debug_selector(|| "Find match count".into()),
                        )
                        .children(
                            [
                                (Shortcut::Previous, "Previous match", Symbol::Previous, -1),
                                (Shortcut::Next, "Next match", Symbol::Next, 1),
                            ]
                            .map(|(key, title, symbol, step)| {
                                icon_button(
                                    title,
                                    self.state.shortcuts.caption(key, title),
                                    symbol,
                                    false,
                                    p,
                                    cx,
                                    move |v, _, cx| v.step(step, cx),
                                )
                                .size(dp(ARROW_SIZE))
                                .debug_selector(move || title.into())
                            }),
                        ),
                )
            });
        column()
            .id("find-box")
            .key_context("ChangeSearch")
            .debug_selector(|| "Find box".into())
            .w(dp(500.))
            .max_w_full()
            .min_w_0()
            .p(dp(PANEL_PADDING))
            .occlude()
            .rounded(dp(20.))
            .bg(rgb(p.surface(Surface::FLOATING_FIND)))
            .shadow(Elevation::Menu.shadows(self.state.zoom))
            .capture_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" && v.dismiss_find(w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(
                row().gap(dp(GAP)).child(options).child(query).child(
                    icon_button(
                        "dismiss-search",
                        "Close search",
                        Symbol::Close,
                        false,
                        p,
                        cx,
                        |v, w, cx| v.close_find(w, cx),
                    )
                    .size(dp(OPTION_SIZE)),
                ),
            )
            .when(!self.search_pending && self.hits.truncated, |s| {
                s.child(
                    message(
                        Severity::Warning,
                        "10,000+ matches. Narrow your search.".into(),
                    )
                    .debug_selector(|| "Find limit".into()),
                )
            })
            .when_some(self.search_error.clone(), |s, error| {
                s.child(
                    message(Severity::Error, error.into()).debug_selector(|| "Find error".into()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Palette, THEMES, query_frame};
    use gpui::{Styled, rgb};

    #[test]
    fn find_field_keeps_its_layer_inside_the_dialog() {
        for name in THEMES {
            let p = Palette::new(name, false);
            let dialog = p.for_dialog();
            for focused in [false, true] {
                let mut field = query_frame(dialog, focused);
                assert_eq!(field.style().background, Some(rgb(p.layer).into()));
                let border = if focused { p.accent } else { p.layer };
                assert_eq!(field.style().border_color, Some(rgb(border).into()));
            }
        }
    }
}
