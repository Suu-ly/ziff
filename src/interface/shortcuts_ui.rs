use super::*;
use crate::shortcuts::ShortcutPanel;

impl Viewer {
    pub(super) fn shortcut_overlay(
        &self,
        panel: &ShortcutPanel,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let entrance = self
            .entrance("shortcut-entry", w, cx)
            .with_scrim(theme::dialog_backdrop());
        let p = self.colors.for_dialog();
        let zoom = self.state.zoom;
        let viewport = w.viewport_size();
        let header = row()
            .relative()
            .flex_shrink_0()
            .justify_between()
            .pl_4()
            .pr_2()
            .py_2()
            .child(label("Shortcuts", p.text).typography(Typography::TitleSmall))
            .child(button(
                "restore-shortcuts",
                "Restore defaults",
                false,
                p,
                cx,
                |v, _, cx| v.apply_shortcuts(Default::default(), cx),
            ))
            .child(
                scroll_separator(&panel.edge, panel.scroll.clone(), p.border, p.border_width)
                    .bottom_0(),
            );
        let commands = column()
            .id("shortcut-list")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&panel.scroll)
            .debug_selector(|| "Shortcut viewport".into())
            // Keep one direct child per command for keyboard scroll_to_item.
            .children(panel.commands.iter().copied().enumerate().map(|(i, cmd)| {
                column()
                    .flex_shrink_0()
                    .px_2()
                    .when(i > 0, |row| row.pt_1())
                    .when(i + 1 == panel.commands.len(), |row| row.pb_2())
                    .child(
                        self.shortcut_row(i, cmd, panel, w, cx)
                            .when(i == 0, |row| row.debug_selector(|| "First shortcut".into()))
                            .when(i + 1 == panel.commands.len(), |row| {
                                row.debug_selector(|| "Last shortcut".into())
                            }),
                    )
            }));
        let popup = popup_surface("shortcut-panel", p, self.state.zoom)
            .debug_selector(|| "Shortcut panel".into())
            .track_focus(&panel.focus)
            .tab_group()
            .font_family(self.state.interface_font.family())
            .typography(Typography::BodySmall)
            .text_color(rgb(p.text))
            .w(zoom.px(544.).min(viewport.width - zoom.px(16.)) * entrance.scale)
            .max_h((viewport.height - zoom.px(72.)) * entrance.scale)
            .child(header)
            .child(column().min_h_0().relative().child(commands).child(
                TrackStyle::RoundedBottom(POPUP_RADIUS).scrollbar(
                    "shortcuts-bar",
                    &panel.scroll,
                    p,
                ),
            ));
        popup_backdrop("shortcut-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, w, cx| {
                    v.close_shortcuts(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(entrance.panel(popup, Placement::TopCenter))
    }
    fn shortcut_row(
        &self,
        i: usize,
        cmd: Shortcut,
        panel: &ShortcutPanel,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        const ROW_GROUP: &str = "shortcut-row";
        let focused = self.colors.show_focus && panel.rows[i].is_focused(w);
        // Clear is the row's only focusable child.
        let clear_focused =
            self.colors.show_focus && !focused && panel.rows[i].contains_focused(w, cx);
        let recording = panel.capture == Some(cmd);
        let selected = focused || recording;
        let p = self.colors.for_dialog().for_row(selected);
        let name = self.state.shortcuts.label(cmd);
        let keys = self.state.shortcuts.hint(cmd);
        let bound = !keys.is_empty();
        let caps = if recording {
            label("Press keys…", p.tint_hover_ink).typography(Typography::BodySmall)
        } else if bound {
            label(keys, p.text)
                .debug_selector(move || format!("Shortcut keys {}", name))
                .typography(Typography::BodySmall)
                .flex()
                .items_center()
                .h(dp(20.))
                .px(dp(8.))
                .rounded_full()
                .map(hover_style::row_badge(ROW_GROUP, selected, p))
        } else {
            label("Unassigned", p.dim).typography(Typography::BodySmall)
        };
        let clear = row()
            .id(("clear-binding", i))
            .debug_selector(move || format!("Clear {}", name))
            .size(dp(32.))
            .flex_shrink_0()
            .rounded_full()
            .justify_center()
            .hover_tooltip("Clear shortcut")
            .when(!bound, |s| {
                s.map(disabled_style::block_parent)
                    .child(disabled_style::icon(Symbol::Eraser, p))
            })
            .when(bound, |s| {
                s.child(Symbol::Eraser.icon(p.dim))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .when(clear_focused, |s| s.bg(rgb(p.tint)))
                    // A recording row already has the focused hover tint.
                    .hover(hover_style::control(clear_focused && !selected, p))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        cx.stop_propagation();
                        v.clear_shortcut(cmd, cx)
                    }))
            });
        column()
            .flex_shrink_0()
            .child(
                row()
                    .id(("shortcut-row", i))
                    .group(ROW_GROUP)
                    .text_color(rgb(p.text))
                    .w_full()
                    .rounded(dp(8.))
                    .debug_selector(move || format!("Bind {}", name))
                    .track_focus(&panel.rows[i])
                    .child(self.reveal_focus(&panel.rows[i], &panel.scroll))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(rgb(p.tint)))
                    .hover(hover_style::row(selected, p))
                    .gap_2()
                    .px_2()
                    .py_1()
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if let Some(panel) = &v.shortcut_panel {
                            w.focus(&panel.rows[i]);
                        }
                        v.capture_shortcut(cmd, cx);
                    }))
                    .child(div().flex_1().min_w_0().child(name))
                    .child(caps)
                    .child(if bound {
                        self.scroll_button(clear, &panel.scroll).into_any_element()
                    } else {
                        clear.into_any_element()
                    }),
            )
            .when(recording && !panel.error.is_empty(), |s| {
                s.child(error_message(panel.error.clone(), p).px_2())
            })
    }
}
