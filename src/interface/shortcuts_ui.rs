use super::*;
use crate::shortcuts::ShortcutPanel;

impl Viewer {
    pub(super) fn shortcut_overlay(
        &self,
        panel: &ShortcutPanel,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let entrance = self.entrance("shortcut-entry", w, cx);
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
            .child(
                label("Shortcuts", p.text)
                    .text_size(dp(16.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(button(
                "restore-shortcuts",
                "Restore defaults",
                false,
                p,
                cx,
                |v, _, cx| v.apply_shortcuts(Default::default(), cx),
            ))
            .child(scroll_separator(&panel.edge, panel.scroll.clone(), p).bottom_0());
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
                    .pt(dp(if i == 0 { 8. } else { 4. }))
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
            .text_size(dp(12.))
            .text_color(rgb(p.text))
            .w(zoom.px(544.).min(viewport.width - zoom.px(16.)) * entrance.scale)
            .max_h((viewport.height - zoom.px(72.)) * entrance.scale)
            .child(header)
            .child(
                column()
                    .min_h_0()
                    .relative()
                    .child(commands)
                    .child(scrollbar::area("shortcuts-bar", &panel.scroll, p)),
            );
        popup_backdrop("shortcut-backdrop")
            .bg(black().opacity(0.24 * entrance.opacity))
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
        let focused = panel.rows[i].is_focused(w);
        // Clear is the row's only focusable child.
        let clear_focused = !focused && panel.rows[i].contains_focused(w, cx);
        let recording = panel.capture == Some(cmd);
        let selected = focused || recording;
        let p = self.colors.for_dialog().for_row(selected);
        let name = self.state.shortcuts.label(cmd);
        let keys = self.state.shortcuts.hint(cmd);
        let bound = !keys.is_empty();
        let caps = if recording {
            label("Press keys…", p.tint_hover_ink)
        } else if bound {
            label(keys, p.text)
                .debug_selector(move || format!("Shortcut keys {}", name))
                .line_height(dp(20.))
                .px(dp(8.))
                .rounded_full()
                .bg(rgb(p.layer))
        } else {
            label("Unassigned", p.dim)
        };
        let clear = row()
            .id(("clear-binding", i))
            .debug_selector(move || format!("Clear {}", name))
            .size(dp(32.))
            .flex_shrink_0()
            .rounded_full()
            .justify_center()
            .tooltip(|w, cx| gpui_component::tooltip::Tooltip::new("Clear shortcut").build(w, cx))
            .child(Symbol::Eraser.icon(p.dim))
            .when(!bound, |s| s.opacity(0.38))
            .when(bound, |s| {
                s.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus(move |s| s.bg(rgb(p.tint)))
                    .hover(move |s| s.bg(rgb(p.row_hover(clear_focused))))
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
                    .text_color(rgb(p.text))
                    .w_full()
                    .rounded(dp(8.))
                    .debug_selector(move || format!("Bind {}", name))
                    .track_focus(&panel.rows[i])
                    .child(reveal_focus(&panel.rows[i], &panel.scroll))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(rgb(p.tint)))
                    .hover(move |s| s.bg(rgb(p.row_hover(selected))))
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
                        scroll_button(clear, &panel.scroll).into_any_element()
                    } else {
                        clear.into_any_element()
                    }),
            )
            .when(recording && !panel.error.is_empty(), |s| {
                s.child(error_message(panel.error.clone(), p).px_2())
            })
    }
}
