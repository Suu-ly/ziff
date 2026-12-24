use super::*;

#[derive(PartialEq)]
struct HoverFrame {
    viewport: Size<Pixels>,
    extent: Size<Pixels>,
    pointer: Point<Pixels>,
    margin: Pixels,
}

struct HoverSurface {
    frame: HoverFrame,
    placement: Placement,
    scroll: ScrollHandle,
    scale: f32,
}

impl HoverFrame {
    fn surface(self, previous: Option<HoverSurface>, scale: f32, w: &Window) -> HoverSurface {
        let placement = previous
            .as_ref()
            .filter(|s| s.frame == self)
            .map(|s| s.placement)
            .unwrap_or_else(|| {
                Placement::Pointer {
                    at: self.pointer,
                    margin: self.margin,
                }
                .prepare(self.extent, w)
            });
        let scroll = previous.map_or_else(ScrollHandle::new, |surface| {
            if surface.scale != scale {
                let offset = surface.scroll.offset() * (scale / surface.scale);
                surface.scroll.set_offset(offset);
            }
            surface.scroll
        });
        HoverSurface {
            frame: self,
            placement,
            scroll,
            scale,
        }
    }
}

impl Viewer {
    pub(super) fn hover_card(&self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors.for_dialog();
        let entrance = self.entrance(("hover-entry", self.hover.generation as usize), w, cx);
        let inset = hover_docs::content_inset(w) * 2.;
        let max_width = (self
            .state
            .zoom
            .px(440.)
            .min(w.viewport_size().width - self.state.zoom.px(16.))
            - inset)
            .max(px(1.));
        let layout = self.hover_layout(max_width, w, cx);
        let content = layout.size;
        let extent = size(
            content.width + inset,
            (content.height + inset).min(w.viewport_size().height * 0.45),
        );
        let frame = HoverFrame {
            viewport: w.viewport_size(),
            extent,
            pointer: self.hover.anchor,
            margin: self.state.zoom.px(4.),
        };
        let generation = self.hover.generation;
        let key = ("hover-surface", generation as usize);
        let (placement, scroll) = w.with_global_id(key.into(), |id, w| {
            w.with_element_state(id, |previous, w| {
                let surface = frame.surface(previous, entrance.scale, w);
                ((surface.placement, surface.scroll.clone()), surface)
            })
        });
        let body = self.hover_body(layout, entrance.scale, scroll.clone(), w, cx);
        let card = column()
            .relative()
            .id("semantic-hover")
            .debug_selector(|| "Symbol information".into())
            .w(extent.width * entrance.scale)
            .h(extent.height * entrance.scale)
            .overflow_hidden()
            .rounded(dp(12.))
            .bg(rgb(p.panel))
            .border(px(entrance.scale))
            .border_color(rgb(p.border))
            .text_color(rgb(p.text))
            .shadow(Elevation::Menu.shadows(self.state.zoom))
            .occlude()
            .on_mouse_move(cx.listener(move |v, event: &MouseMoveEvent, _, _| {
                if v.hover.generation == generation {
                    v.hover.track_pointer(event.position)
                }
            }))
            .child(
                column()
                    .id("hover-scroller")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .debug_selector(|| "Hover viewport".into())
                    .child(
                        column()
                            .debug_selector(|| "Hover content".into())
                            .flex_shrink_0()
                            .p_3()
                            .child(body),
                    ),
            )
            .child(scrollbar::area("hover-bar", &scroll, p));
        entrance.panel(card, placement)
    }

    pub(super) fn definition_picker(
        &self,
        targets: &[crate::lsp::Definition],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors.for_dialog();
        let choice = p.for_row(false);
        let generation = self.hover.generation;
        let scroll = w
            .use_keyed_state(
                ("definition-scroll", self.hover.generation as usize),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone();
        let entrance = self.entrance(("definitions-entry", self.hover.generation as usize), w, cx);
        let list = popup_surface("definition-picker", p, self.state.zoom)
            .debug_selector(|| "Definition choices".into())
            .relative()
            .w(dp(380.))
            .max_h(dp(240.))
            .child(
                column()
                    .id(("definition-scroller", generation))
                    .min_h_0()
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .debug_selector(|| "Definition viewport".into())
                    .child(
                        column()
                            .debug_selector(|| "Definition content".into())
                            .flex_shrink_0()
                            .p_2()
                            .child(label("Go to definition", p.dim).px_2().py_1())
                            .children(targets.iter().cloned().enumerate().map(|(i, target)| {
                                let title = format!(
                                    "{}:{}",
                                    target.path.display(),
                                    target.range.start.line + 1
                                );
                                row_control(("definition", i), false, choice)
                                    .debug_selector(move || format!("definition-choice-{i}"))
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .child(self.definition_label(
                                        &title,
                                        entrance.scale,
                                        choice.text,
                                        w,
                                    ))
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(title.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        if v.hover.generation == generation
                                            && v.definition_choices().and_then(|items| items.get(i))
                                                == Some(&target)
                                        {
                                            v.open_definition(target.clone(), w, cx);
                                        }
                                    }))
                                    .map(|button| scroll_button(button, &scroll))
                            })),
                    ),
            )
            .child(scrollbar::area("definitions-bar", &scroll, p));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, cx| {
                    if v.hover.generation == generation {
                        v.dismiss_hover(cx);
                    }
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

    pub(super) fn toast_stack(
        &self,
        server: Option<ServerToast>,
        warnings: Vec<WarningToast>,
        feedback_below: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let zoom = self.state.zoom;
        let p = self.colors.for_dialog();
        let mut cards = Vec::new();
        if let Some(frame) = server {
            let card = self
                .feedback_card(p)
                .debug_selector(|| "Server toast".into())
                .child(self.server_notice(frame, p, cx));
            cards.push((
                card,
                frame.progress,
                ElementId::from(("server-slide", frame.adapter as usize)),
            ));
        }
        for frame in warnings {
            let id = frame.id;
            let key = ElementId::from((ElementId::from("review-warning"), frame.message.clone()));
            let body = column()
                .id(key.clone())
                .w_full()
                .min_w_0()
                .when(!frame.exiting, |s| {
                    s.occlude().on_hover(cx.listener(move |v, over, _, cx| {
                        v.warnings.hover(id, *over);
                        cx.notify();
                    }))
                })
                .child(warning(frame.message, p));
            let card = self
                .feedback_card(p)
                .debug_selector(|| format!("Warning toast {id}"))
                .child(body);
            cards.push((card, frame.progress, key));
        }
        // Measure from the bottom up. Each card contributes its animated height
        // to the stack, keeping layout, pointer targets and painting together.
        canvas(
            move |anchor, w, cx| {
                let viewport = w.viewport_size();
                let width = zoom
                    .px(352.)
                    .min(viewport.width * 0.9)
                    .min(viewport.width - zoom.px(32.))
                    .max(px(1.));
                let mut bottom = anchor.top();
                let mut elements = Vec::new();
                for (card, progress, key) in cards.into_iter().rev() {
                    let mut toast = card.w(width).into_any_element();
                    let extent = toast.layout_as_root(
                        size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
                        w,
                        cx,
                    );
                    let above = feedback_below || !elements.is_empty();
                    // Keep the same destination during a reversal or when the
                    // card below finishes its exit a frame earlier.
                    let clipped = w.with_global_id(key, |id, w| {
                        w.with_element_state(id, |previous: Option<bool>, _| {
                            let clipped = if progress >= 1. {
                                above
                            } else {
                                previous.unwrap_or(above)
                            };
                            (clipped, clipped)
                        })
                    });
                    let extra = if clipped {
                        px(0.)
                    } else {
                        viewport.height - anchor.top()
                    };
                    let y = bottom - extent.height * progress + extra * (1. - progress);
                    let mask = ((above || clipped) && progress < 1.).then(|| ContentMask {
                        bounds: Bounds::new(
                            point(px(0.), px(0.)),
                            size(viewport.width, bottom.max(px(0.))),
                        ),
                    });
                    w.with_content_mask(mask.clone(), |w| {
                        toast.prepaint_at(point(anchor.right() - extent.width, y), w, cx);
                    });
                    bottom -= (extent.height + zoom.px(8.)) * progress;
                    elements.push((toast, mask));
                }
                elements
            },
            |_, mut elements, w, cx| {
                for (element, mask) in elements.iter_mut().rev() {
                    w.with_content_mask(mask.take(), |w| element.paint(w, cx));
                }
            },
        )
        .size(px(0.))
    }

    fn server_notice(&self, frame: ServerToast, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let adapter = frame.adapter;
        let name = adapter.name();
        let (selector, body) = match frame.message {
            ServerMessage::Installing => (
                "Installing language server",
                label(format!("Installing {name} language server…"), p.text)
                    .line_height(dp(18.))
                    .whitespace_normal(),
            ),
            ServerMessage::Installed => (
                "Installed language server",
                label(format!("{name} language server installed"), p.text)
                    .line_height(dp(18.))
                    .whitespace_normal(),
            ),
            ServerMessage::Missing => {
                let message = if adapter == crate::lsp::LanguageAdapter::Swift {
                    "SourceKit-LSP is unavailable. Install Xcode or a Swift toolchain to enable hover and definitions.".into()
                } else {
                    format!(
                        "The {name} language server is unavailable. Open Settings to install it or retry."
                    )
                };
                ("Missing language server", warning(message, p))
            }
        };
        column()
            .id(("server-notice", adapter as usize))
            .debug_selector(move || selector.into())
            .w_full()
            .min_w_0()
            .gap_2()
            .when(!frame.exiting, |s| {
                s.occlude().on_hover(cx.listener(move |v, over, _, cx| {
                    v.server_notices.hover(adapter, *over);
                    cx.notify();
                }))
            })
            .child(body)
            .child(
                row()
                    .justify_end()
                    .child(self.server_settings_button(frame, p, cx)),
            )
    }

    fn server_settings_button(
        &self,
        frame: ServerToast,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        const TITLE: &str = "Open Settings";
        if frame.exiting {
            // Preserve the button's geometry without registering focus or pointer handlers.
            return button_body(
                button_frame("exiting-server-settings"),
                TITLE.into(),
                p.text,
                cx,
            );
        }
        button(
            "open-server-settings",
            TITLE,
            false,
            p,
            cx,
            move |v, w, cx| v.reveal_server(frame.adapter, w, cx),
        )
    }

    pub(super) fn language_server_settings(&self, w: &Window, cx: &Context<Self>) -> Div {
        let adapters = crate::lsp::LanguageAdapter::ALL;
        settings_options()
            .when_some(self.server_notices.reveal, |list, target| {
                list.on_children_prepainted(cx.processor(
                    move |v, rows: Vec<Bounds<Pixels>>, _, cx| {
                        if v.server_notices.reveal.take() == Some(target)
                            && let Some((_, row)) =
                                adapters.into_iter().zip(rows).find(|(id, _)| *id == target)
                        {
                            let scroll = &v.settings_scroll;
                            let y = scroll.offset().y + scroll.bounds().top() - row.top();
                            scroll.set_offset(point(px(0.), y));
                            cx.notify();
                        }
                    },
                ))
            })
            .children(adapters.into_iter().enumerate().map(|(i, adapter)| {
                let (top, bottom) = option_corners((i, adapters.len()), 0.);
                self.server_row(adapter, w, cx)
                    .rounded_t(top)
                    .rounded_b(bottom)
            }))
    }

    fn server_row(
        &self,
        adapter: crate::lsp::LanguageAdapter,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        use crate::lsp::install::Status;
        let p = self.colors;
        let install = self.language_servers[&adapter].read(cx);
        let swift = adapter == crate::lsp::LanguageAdapter::Swift;
        let (detail, action) = match &install.status {
            Status::Available if adapter == crate::lsp::LanguageAdapter::Swift => {
                ("Uses the Swift toolchain".into(), "Detect")
            }
            Status::Missing if swift => ("Swift toolchain unavailable".into(), "Detect"),
            Status::Missing if install.installed_before => {
                ("Server unavailable".into(), "Reinstall")
            }
            Status::Missing => ("No installed server found".into(), "Install"),
            Status::Available if install.installed_before => {
                ("Checks on first use".into(), "Reinstall")
            }
            Status::Available if adapter == crate::lsp::LanguageAdapter::Go => {
                ("Installs on first use with Go".into(), "Install")
            }
            Status::Available => ("Installs on first use".into(), "Install"),
            Status::Ready(tools) if !tools.managed => {
                (format!("System · {}", tools.version), "Disable")
            }
            Status::Ready(tools) => (format!("Version {}", tools.version), "Remove"),
            Status::Checking => ("Checking…".into(), "Remove"),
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
            .child(
                self.styled_fitted_label(
                    &detail,
                    px(12.),
                    TextStyle {
                        color: rgb(p.dim).into(),
                        ..w.text_style()
                    },
                    w,
                )
                .w_full()
                .h(dp(16.))
                .debug_selector(|| selector("Language server version")),
            )
            .id(("server-details", adapter as usize))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(format!("{} · {detail}", adapter.id()))
                    .build(w, cx)
            });
        let removing = matches!(
            install.status,
            Status::Ready(_) | Status::Checking | Status::Installing(_)
        );
        let header = row().w_full().gap_2().child(details).child(
            button(
                ("manage-server", adapter as usize),
                action,
                false,
                p,
                cx,
                move |v, _, cx| {
                    v.server_notices.dismiss(adapter, cx);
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
            .debug_selector(|| selector("Language server action"))
            .map(|button| scroll_button(button, &self.settings_scroll)),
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
            .when(matches!(install.status, Status::Missing), |s| {
                s.child(warning(
                    if swift {
                        "Install a Swift toolchain to enable symbol navigation."
                    } else if adapter == crate::lsp::LanguageAdapter::Go {
                        "Install Go before installing gopls."
                    } else if install.installed_before {
                        "Reinstall this server to enable hover and definitions."
                    } else {
                        "Install this server to enable hover and definitions."
                    },
                    p,
                ))
            })
            .when_some(error, |s, err| {
                s.child(
                    error_message(err.clone(), p)
                        .debug_selector(|| selector("Language server error")),
                )
            })
            .children(
                [
                    install.cleanup_error.as_ref(),
                    self.hover.errors.get(&adapter),
                ]
                .into_iter()
                .flatten()
                .map(|message| error_message(message.clone(), p)),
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
        fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |v, cx| v.language_server_settings(w, cx))
        }
    }

    #[gpui::test]
    fn floating_controls_share_the_dialog_palette_in_both_appearances(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        cx.update(gpui_component::init);
        let (preview, cx) = cx.add_window_view(|w, cx| {
            SettingsRow(cx.new(|cx| Viewer::new(data.path().into(), w, cx)))
        });
        cx.update(|w, cx| {
            preview.read(cx).0.clone().update(cx, |v, cx| {
                for theme in ["GitHub Light", "GitHub Dark", "Solarized Dark"] {
                    v.state.theme = theme.into();
                    v.set_theme(w, cx);
                    let dialog = v.colors.for_dialog();
                    let background = Some(gpui::rgb(dialog.panel).into());
                    assert_eq!(v.floating_find(w, cx).style().background, background);
                    assert_eq!(
                        v.swatches(crate::theme::ColorSetting::Background, w, cx)
                            .style()
                            .background,
                        background
                    );
                    assert_eq!(v.feedback_card(dialog).style().background, background);
                    assert_eq!(
                        gpui_component::Theme::global(cx).popover,
                        gpui::rgb(dialog.panel).into()
                    );
                    let frame = super::ServerToast {
                        adapter: crate::lsp::LanguageAdapter::Python,
                        message: super::ServerMessage::Missing,
                        progress: 1.,
                        exiting: false,
                    };
                    let mut button = v.server_settings_button(frame, dialog, cx);
                    assert!(button.style().background.is_none());
                    assert_eq!(
                        button.text_style().as_ref().unwrap().color,
                        Some(gpui::rgb(dialog.text).into())
                    );
                }
            });
        });
    }

    #[gpui::test]
    fn install_reinstall_and_retry_start_on_the_first_click(cx: &mut TestAppContext) {
        use crate::lsp::LanguageAdapter;
        let data = tempfile::tempdir().unwrap();
        cx.update(gpui_component::init);
        let (preview, cx) = cx.add_window_view(|w, cx| {
            SettingsRow(cx.new(|cx| Viewer::new(data.path().into(), w, cx)))
        });
        let viewer = cx.update(|_, cx| preview.read(cx).0.clone());
        let adapter = LanguageAdapter::TypeScript;
        let server = cx.update(|_, cx| viewer.read(cx).language_servers[&adapter].clone());
        for status in [
            Status::Available,
            Status::Missing,
            Status::Removed,
            Status::Failed("Previous attempt".into()),
        ] {
            cx.update(|w, cx| {
                server.update(cx, |s, _| s.status = status);
                w.refresh();
            });
            cx.run_until_parked();
            let action = cx.debug_bounds("Language server action").unwrap();
            cx.simulate_click(action.center(), Default::default());
            cx.run_until_parked();
            // Tests use the offline fixture or report a missing test package.
            cx.update(|_, cx| match &server.read(cx).status {
                Status::Ready(_) => {}
                Status::Failed(error) => assert_ne!(error, "Previous attempt"),
                _ => panic!("the first click did not start installation"),
            });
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
            let mut server = Tools::new("tsgo".into());
            server.version = "2026.12.13+development-build-with-a-long-commit-identifier".into();
            for status in [
                Status::Missing,
                Status::Ready(server),
                Status::Installing("Downloading"),
                Status::Failed(
                    "Unable to finish installing the language server. Please try again.".into(),
                ),
                Status::Removed,
            ] {
                let failed = matches!(status, Status::Failed(_));
                let version = match &status {
                    Status::Ready(tools) => Some(format!("Version {}", tools.version)),
                    _ => None,
                };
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
                if let Some(version) = version {
                    let detail = cx.debug_bounds("Language server version").unwrap();
                    assert!(detail.right() <= stack.right() && detail.size.height == px(rem_size));
                    cx.update(|w, _| {
                        let run = w.text_style().to_run(version.len());
                        let full = w.text_system().shape_line(
                            version.into(),
                            px(rem_size * 0.75),
                            std::slice::from_ref(&run),
                            None,
                        );
                        let line = Viewer::fit_filename(&full, run, detail.size.width, w);
                        assert!(line.text.ends_with('…') && line.width <= detail.size.width);
                    });
                }
                if failed {
                    let error = cx.debug_bounds("Language server error").unwrap();
                    assert!(error.top() > stack.bottom().max(button.bottom()));
                    let icon = cx.debug_bounds("Error icon").unwrap();
                    let message = cx.debug_bounds("Error text").unwrap();
                    assert!((icon.size.width - px(rem_size * 0.75)).abs() <= px(1.));
                    assert!((message.left() - icon.right() - px(rem_size * 0.5)).abs() <= px(1.));
                    assert!(
                        (message.top() + px(rem_size * 9. / 16.) - icon.center().y).abs() <= px(1.)
                    );
                }
            }
        }
    }
}
