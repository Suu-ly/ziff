use super::*;
use crate::store::Totals;

fn changes(counts: Totals, p: Palette) -> Div {
    row()
        .gap_2()
        .child(label(format!("+{}", counts.added), p.addition().ink))
        .child(label(format!("−{}", counts.removed), p.deletion().ink))
}

fn breakdown(counts: ReviewCounts, p: Palette, text: &picker_text::PickerText, w: &Window) -> Div {
    let rows = [
        ("All files", counts.all),
        ("After filters", counts.filtered),
    ]
    .into_iter()
    .chain(counts.group.map(|group| ("Within group", group)));
    // Shape and measure the settled glyphs once. Each column then scales
    // with the panel instead of reflowing at intermediate font sizes.
    let cell = |value: String, color| {
        row()
            .h(dp(32.))
            .child(text.prepare(text.label(value, color), w).element())
    };
    // Size each numeric column to its longest value, including large diffs.
    let numbers = |format: fn(Totals) -> String, color| {
        column()
            .items_end()
            .children(rows.clone().map(|(_, totals)| cell(format(totals), color)))
    };
    row()
        .gap_4()
        .px_4()
        .py_2()
        .child(
            column()
                .min_w(dp(106.))
                .children(rows.clone().map(|(name, _)| {
                    cell(name.into(), p.text).debug_selector(move || name.into())
                })),
        )
        .child(numbers(
            |t| match t.files {
                1 => "1 file".into(),
                n => format!("{n} files"),
            },
            p.dim,
        ))
        .child(numbers(|t| format!("+{}", t.added), p.addition().ink))
        .child(numbers(|t| format!("−{}", t.removed), p.deletion().ink))
}

impl Viewer {
    pub(super) fn counts_button(&self, counts: Option<ReviewCounts>, cx: &Context<Self>) -> Div {
        let Some(counts) = counts else {
            return div().h(dp(ICON_BUTTON_SIZE));
        };
        let p = self.colors;
        let info_color = if self.counts_open { p.accent } else { p.dim };
        let anchor = self.counts_anchor.clone();
        let button = control("line-counts", self.counts_open, p)
            .track_focus(&self.counts_focus)
            .debug_selector(|| "Line counts".into())
            .h(dp(ICON_BUTTON_SIZE))
            .pl_3()
            .pr(dp(10.))
            .gap_2()
            .child(changes(counts.current(), p))
            .child(Symbol::InfoCircle.icon(info_color))
            .on_click(cx.listener(|v, _, w, cx| {
                w.focus(&v.counts_focus);
                v.counts_open = !v.counts_open;
                cx.stop_propagation();
                cx.notify();
            }));
        row()
            .flex_shrink_0()
            .child(button)
            .on_children_prepainted(move |bounds, _, _| {
                anchor.set(bounds[0]);
            })
    }

    pub(super) fn counts_popup(
        &self,
        counts: ReviewCounts,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors.for_menu();
        let anchor = self.counts_anchor.clone();
        let entrance = self.entrance("line-count-entry", w, cx);
        let text = w.with_global_id("line-count-labels".into(), |_, w| {
            picker_text::PickerText::new(self, entrance.scale, w)
        });
        let panel = breakdown(counts, p, &text, w)
            .id("line-count-breakdown")
            .debug_selector(|| "Line count breakdown".into())
            .bg(rgb(p.surface(Surface::Menu)))
            .occlude()
            .on_mouse_down_out(cx.listener(|v, event: &MouseDownEvent, _, cx| {
                if !v.counts_anchor.get().contains(&event.position) {
                    v.counts_open = false;
                    cx.notify();
                }
            }));
        let style = popup_ui::Backdrop::menu(Elevation::Menu, dp(12.), dp(12.));
        let panel = entrance.menu_surface(panel, self.state.zoom, style);
        entrance.place(move |_, _| Some((panel, Placement::ControlEnd(anchor.get()))))
    }
}
