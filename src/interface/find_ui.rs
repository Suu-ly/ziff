use super::*;
use crate::search::Flag;

impl Viewer {
    pub(super) fn floating_find(
        &self,
        compact: bool,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let value = self.ui.find.read(cx).value();
        let options = row().gap(dp(2.)).children(
            [
                ("Match Case", "Aa", Flag::Case),
                ("Whole Word", "ab", Flag::Word),
                ("Regex", ".*", Flag::Regex),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (title, glyph, flag))| {
                let selected = self.search_options.enabled(flag);
                let inner = group_corner(14., self.choices.progress(title, selected));
                control(title, selected, p)
                    .size(dp(28.))
                    .rounded_l(if index == 0 { dp(14.) } else { inner })
                    .rounded_r(if index == 2 { dp(14.) } else { inner })
                    .bg(rgb(if selected { p.tint } else { p.panel }))
                    .debug_selector(move || title.into())
                    .child(label(glyph, if selected { p.accent } else { p.text }))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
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
        let query = row()
            .debug_selector(|| "Find query field".into())
            .min_w_0()
            .flex_1()
            .min_h(dp(28.))
            .rounded(dp(14.))
            .bg(rgb(p.panel))
            .border(dp(1.))
            .border_color(rgb(
                if self.ui.find.read(cx).focus_handle(cx).is_focused(w) {
                    p.accent
                } else {
                    p.layer
                },
            ))
            .p(dp(2.))
            .child(
                div().min_w_0().flex_1().child(
                    input(&self.ui.find, p, w, cx)
                        .rounded(dp(14.))
                        .bg(transparent_black())
                        .border_0()
                        .px(dp(8.))
                        .py(dp(2.))
                        .min_h(dp(22.))
                        .max_h(dp(58.)),
                ),
            )
            .when(!value.is_empty(), |s| {
                s.child(
                    row()
                        .gap(dp(4.))
                        .child(
                            label(format!("{count}/{}", self.hits.len()), p.dim)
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
                                .size(dp(22.))
                                .debug_selector(move || title.into())
                            }),
                        ),
                )
            });
        let mut options = Some(options);
        column()
            .id("find-box")
            .key_context("ChangeSearch")
            .debug_selector(|| "Find box".into())
            .w(dp(500.))
            .max_w_full()
            .min_w_0()
            .p(dp(6.))
            .gap(dp(4.))
            .occlude()
            .rounded(dp(20.))
            .when(compact || self.search_error.is_some(), |s| s.px(dp(16.)))
            .bg(rgb(p.layer))
            .shadow_md()
            .capture_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" && v.dismiss_find(w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(
                row()
                    .gap(dp(4.))
                    .children(options.take_if(|_| !compact))
                    .child(query)
                    .child(
                        icon_button(
                            "dismiss-search",
                            "Close search",
                            Symbol::Close,
                            false,
                            p,
                            cx,
                            |v, w, cx| v.close_find(w, cx),
                        )
                        .size(dp(28.)),
                    ),
            )
            .children(options)
            .when_some(self.search_error.clone(), |s, error| {
                s.child(label(error, p.minus).px_2())
            })
    }
}
