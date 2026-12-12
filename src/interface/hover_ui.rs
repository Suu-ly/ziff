use super::*;
use crate::hover::Block;
use gpui_component::text::TextView;

impl Viewer {
    pub(super) fn hover_card(&self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let width = self
            .state
            .zoom
            .px(440.)
            .min(w.viewport_size().width - self.state.zoom.px(16.));
        let card =
            column()
                .id("semantic-hover")
                .debug_selector(|| "Symbol information".into())
                .w(width)
                .max_h(w.viewport_size().height * 0.45)
                .overflow_y_scroll()
                .gap_2()
                .p_3()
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
                .children(self.hover.content.iter().enumerate().map(|(index, block)| {
                    match block {
                        Block::Prose(markdown) => div()
                            .debug_selector(|| "Hover documentation".into())
                            .child(
                                TextView::markdown(
                                    (
                                        SharedString::from(format!(
                                            "hover-doc-{}",
                                            self.hover.generation
                                        )),
                                        index,
                                    ),
                                    markdown.clone(),
                                    w,
                                    cx,
                                )
                                .text_size(dp(12.))
                                .selectable(true)
                                .text_color(rgb(p.token(0))),
                            )
                            .into_any_element(),
                        Block::Rich(doc) => div()
                            .debug_selector(|| "Hover documentation".into())
                            .child(self.hover_document(
                                format!("hover-doc-{}-{index}", self.hover.generation),
                                doc,
                                w,
                                cx,
                            ))
                            .into_any_element(),
                        Block::Code(lines) => self.hover_code_block(lines).into_any_element(),
                    }
                }));
        anchored()
            .position(self.hover.anchor)
            .snap_to_window_with_margin(self.state.zoom.px(4.))
            .child(card)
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

    pub(super) fn language_server_settings(&self, cx: &Context<Self>) -> Div {
        let p = self.colors;
        use crate::hover::install::{Status, VERSION};
        let install = self.language_server.read(cx);
        let (detail, action) = match &install.status {
            Status::Available => ("Installs on first use".to_owned(), None),
            Status::Ready(_) => (format!("Version {VERSION}"), Some("Remove")),
            Status::Installing(stage) => (format!("{stage} {VERSION}…"), Some("Remove")),
            Status::Removed => ("Removed".to_owned(), Some("Reinstall")),
            Status::Failed(_) => ("Installation failed".to_owned(), Some("Retry")),
        };
        let details = column()
            .debug_selector(|| "Language server details".into())
            .min_w_0()
            .flex_1()
            .child(label("TypeScript", p.text).line_height(dp(18.)))
            .child(label(detail, p.dim).line_height(dp(16.)));
        let header = row()
            .w_full()
            .gap_2()
            .child(details)
            .when_some(action, |r, action| {
                let removing = action == "Remove";
                r.child(
                    button("manage-tsgo", action, false, p, cx, move |v, _, cx| {
                        v.language_server.update(cx, |s, cx| {
                            if removing {
                                s.remove(cx);
                            } else {
                                s.install(cx);
                            }
                        });
                    })
                    .when(removing, |b| b.text_color(rgb(p.minus)))
                    .debug_selector(|| "Language server action".into()),
                )
            });
        let install_error = match &install.status {
            Status::Failed(error) => Some(error),
            _ => None,
        };
        column()
            .w_full()
            .debug_selector(|| "Language server group".into())
            .gap_2()
            .p_3()
            .bg(rgb(p.panel))
            .rounded(dp(20.))
            .child(header)
            .children(
                [
                    install_error,
                    install.cleanup_error.as_ref(),
                    self.hover.error.as_ref(),
                ]
                .into_iter()
                .flatten()
                .map(|err| {
                    label(err.clone(), p.minus).debug_selector(|| "Language server error".into())
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Viewer;
    use crate::hover::{Tools, install::Status};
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
                        v.language_server.update(cx, |s, _| s.status = status);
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
                if failed {
                    let error = cx.debug_bounds("Language server error").unwrap();
                    assert!(error.top() > stack.bottom().max(button.bottom()));
                }
            }
        }
    }
}
