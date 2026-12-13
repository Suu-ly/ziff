use super::*;

impl Viewer {
    pub(super) fn hover_card(&self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let entrance = self.entrance(("hover-entry", self.hover.generation as usize), w, cx);
        let (natural_width, body) = self.hover_body(w, cx);
        // Two 0.75-rem padding edges and two one-pixel borders.
        let inset = w.rem_size() * 1.5 + px(2.);
        let width = self
            .state
            .zoom
            .px(440.)
            .min(natural_width + inset)
            .min(w.viewport_size().width - self.state.zoom.px(16.))
            .max(px(1.));
        let scroll = w
            .use_keyed_state(
                ("hover-scroll", self.hover.generation as usize),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let card =
            column()
                .relative()
                .id("semantic-hover")
                .debug_selector(|| "Symbol information".into())
                .w(width * entrance.scale)
                .max_h(w.viewport_size().height * 0.45 * entrance.scale)
                .overflow_hidden()
                .rounded(dp(12.))
                .bg(rgb(p.bg))
                .border_1()
                .border_color(rgb(p.border))
                .text_color(rgb(p.code_text))
                .shadow_lg()
                .occlude()
                .on_mouse_move(cx.listener(|v, event: &MouseMoveEvent, _, _| {
                    v.hover.track_pointer(event.position)
                }))
                .child(
                    column()
                        .id("hover-scroller")
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .p_3()
                        .child(body.w(((width - inset) * entrance.scale).ceil().max(px(1.)))),
                )
                .child(scrollbar::area("hover-bar", &scroll, p));
        entrance.panel(
            card,
            Placement::Pointer {
                at: self.hover.anchor,
                margin: self.state.zoom.px(4.),
            },
        )
    }

    pub(super) fn hover_code_block(&self, lines: &[crate::git::Line]) -> Div {
        let p = self.colors;
        column()
            .debug_selector(|| "Hover signature".into())
            .w_full()
            .font_family(self.state.code_font.clone())
            .text_color(rgb(p.code_text))
            .text_size(dp(12.))
            .line_height(dp(18.))
            .children(lines.iter().map(|line| {
                StyledText::new(line.text.clone()).with_highlights(line.tokens.iter().map(
                    |(range, token)| {
                        (
                            range.clone(),
                            HighlightStyle {
                                color: Some(rgb(p.token(*token)).into()),
                                ..Default::default()
                            },
                        )
                    },
                ))
            }))
    }

    pub(super) fn definition_picker(
        &self,
        targets: &[crate::lsp::Definition],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let scroll = w
            .use_keyed_state(
                ("definition-scroll", self.hover.generation as usize),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let entrance = self.entrance(("definitions-entry", self.hover.generation as usize), w, cx);
        let list = popup_surface("definition-picker", p)
            .debug_selector(|| "Definition choices".into())
            .relative()
            .w(dp(380.))
            .max_h(dp(240.))
            .child(
                column()
                    .id("definition-scroller")
                    .min_h_0()
                    .p_2()
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .child(label("Go to definition", p.dim).px_2().py_1())
                    .children(targets.iter().cloned().enumerate().map(|(i, target)| {
                        let title =
                            format!("{}:{}", target.path.display(), target.range.start.line + 1);
                        control(("definition", i), false, p)
                            .debug_selector(move || format!("definition-choice-{i}"))
                            .w_full()
                            .px_2()
                            .py_1()
                            .child(self.definition_label(&title, entrance.scale, w))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                            })
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.open_definition(target.clone(), w, cx)
                            }))
                    })),
            )
            .child(scrollbar::area("definitions-bar", &scroll, p));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.dismiss_hover(cx);
                    cx.stop_propagation();
                }),
            )
            .child(entrance.panel(
                list,
                Placement::Pointer {
                    at: self.hover.anchor,
                    margin: self.state.zoom.px(8.),
                },
            ))
    }

    pub(super) fn language_server_settings(&self, cx: &Context<Self>) -> Div {
        let adapters = crate::lsp::LanguageAdapter::ALL;
        settings_options().children(adapters.into_iter().enumerate().map(|(i, adapter)| {
            let (top, bottom) = option_corners((i, adapters.len()), 0.);
            self.server_row(adapter, cx)
                .rounded_t(top)
                .rounded_b(bottom)
        }))
    }

    fn server_row(&self, adapter: crate::lsp::LanguageAdapter, cx: &Context<Self>) -> Div {
        use crate::lsp::install::Status;
        let p = self.colors;
        let install = self.language_servers[&adapter].read(cx);
        let (detail, action) = match &install.status {
            Status::Available if adapter == crate::lsp::LanguageAdapter::Swift => {
                ("Uses the Swift toolchain".into(), "Detect")
            }
            Status::Available => ("Checks on first use".to_owned(), "Install"),
            Status::Ready(tools) if !tools.managed => {
                (format!("System · {}", tools.version), "Disable")
            }
            Status::Ready(tools) => (format!("Version {}", tools.version), "Remove"),
            Status::Installing(stage) => (format!("{stage}…"), "Remove"),
            Status::Removed => ("Disabled".into(), "Reinstall"),
            Status::Failed(_) => ("Installation failed".into(), "Retry"),
        };
        let selector = move |s: &str| {
            if adapter == crate::lsp::LanguageAdapter::TypeScript {
                s.to_string()
            } else {
                format!("{s}-{}", adapter.id())
            }
        };
        let details = column()
            .debug_selector(|| selector("Language server details"))
            .min_w_0()
            .flex_1()
            .child(
                label(adapter.name(), p.text)
                    .line_height(dp(18.))
                    .truncate(),
            )
            .child(label(detail.clone(), p.dim).line_height(dp(16.)).truncate())
            .id(("server-details", adapter as usize))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(format!("{} · {detail}", adapter.id()))
                    .build(w, cx)
            });
        let removing = matches!(install.status, Status::Ready(_) | Status::Installing(_));
        let header = row().w_full().gap_2().child(details).child(
            button(
                ("manage-server", adapter as usize),
                action,
                false,
                p,
                cx,
                move |v, _, cx| {
                    v.language_servers[&adapter].update(cx, |s, cx| {
                        if removing {
                            s.remove(cx)
                        } else {
                            s.install(cx)
                        }
                    });
                },
            )
            .when(removing, |b| b.text_color(rgb(p.minus)))
            .debug_selector(|| selector("Language server action")),
        );
        let error = if let Status::Failed(e) = &install.status {
            Some(e)
        } else {
            None
        };
        column()
            .w_full()
            .debug_selector(|| selector("Language server group"))
            .gap_2()
            .p_3()
            .bg(rgb(p.panel))
            .child(header)
            .children(
                [
                    error,
                    install.cleanup_error.as_ref(),
                    self.hover.errors.get(&adapter),
                ]
                .into_iter()
                .flatten()
                .map(|err| {
                    label(err.clone(), p.minus).debug_selector(|| selector("Language server error"))
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Viewer;
    use crate::lsp::{Tools, install::Status};
    use crate::store;
    use gpui::{
        Context, Entity, IntoElement, Render, TestAppContext, Window, prelude::*, px, size,
    };

    struct SettingsRow(Entity<Viewer>);

    impl Render for SettingsRow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |v, cx| v.language_server_settings(cx))
        }
    }

    #[gpui::test]
    fn server_actions_center_on_the_name_and_detail(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        store::State {
            repo: data.path().into(),
            ..Default::default()
        }
        .save(data.path())
        .unwrap();
        cx.update(gpui_component::init);
        let (preview, cx) = cx.add_window_view(|w, cx| {
            SettingsRow(cx.new(|cx| Viewer::new(data.path().into(), w, cx)))
        });
        let viewer = cx.update(|_, cx| preview.read(cx).0.clone());
        cx.update(|w, _| {
            let title = "very/long/folder/with/文件夹/final.ts:248";
            let run = w.text_style().to_run(title.len());
            let full =
                w.text_system()
                    .shape_line(title.into(), px(12.), std::slice::from_ref(&run), None);
            let width = full.width * 0.65;
            let fitted = Viewer::fit_definition(&full, run, width, w);
            assert!(fitted.text.starts_with('…') && fitted.text.ends_with("final.ts:248"));
            assert!(fitted.width <= width);
        });
        for (width, rem_size, theme) in [(360., 16., "GitHub Light"), (220., 20., "GitHub Dark")] {
            cx.simulate_resize(size(px(width), px(500.)));
            for status in [
                Status::Ready(Tools::new("tsgo".into())),
                Status::Installing("Downloading"),
                Status::Failed(
                    "Unable to finish installing the language server. Please try again.".into(),
                ),
                Status::Removed,
            ] {
                let failed = matches!(status, Status::Failed(_));
                cx.update(|w, cx| {
                    viewer.update(cx, |v, cx| {
                        v.state.theme = theme.into();
                        v.set_theme(w, cx);
                        v.language_servers[&crate::lsp::LanguageAdapter::TypeScript]
                            .update(cx, |s, _| s.status = status);
                    });
                    w.set_rem_size(px(rem_size));
                    w.refresh();
                });
                cx.run_until_parked();
                let stack = cx.debug_bounds("Language server details").unwrap();
                let button = cx.debug_bounds("Language server action").unwrap();
                assert!((stack.center().y - button.center().y).abs() <= px(1.));
                assert!(stack.right() < button.left());
                let group = cx.debug_bounds("Language server group").unwrap();
                assert!(
                    ((stack.left() - group.left()) - (group.right() - button.right())).abs()
                        <= px(1.),
                    "Unequal insets at {width}pt: {group:?} {stack:?} {button:?}"
                );
                assert!(group.size.width >= px(width) - px(1.));
                let second = cx.debug_bounds("Language server group-gopls").unwrap();
                assert!((second.top() - group.bottom() - px(2. * rem_size / 16.)).abs() < px(1.));
                if failed {
                    let error = cx.debug_bounds("Language server error").unwrap();
                    assert!(error.top() > stack.bottom().max(button.bottom()));
                }
            }
        }
    }
}
