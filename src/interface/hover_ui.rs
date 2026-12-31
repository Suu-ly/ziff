use super::*;
mod layout;
use layout::{MeasuredToast, ToastViewport};
use std::{cell::Cell, rc::Rc};

const DISMISS_SIZE: f32 = 20.;
const HOVER_RADIUS: f32 = 12.;

fn flash_background(severity: Severity, p: Palette, intensity: f32) -> u32 {
    let tint = match severity {
        Severity::Success => p.success(),
        Severity::Error => p.error(),
        Severity::Warning if p.dark => 0xffb15a,
        Severity::Warning => 0xffae39,
    };
    theme::mix(
        p.surface(Surface::Dialog),
        tint,
        (22. * intensity).round() as u32,
    )
}

#[derive(Clone, Copy)]
enum ToastTarget {
    Review(usize),
    Server(crate::lsp::LanguageAdapter),
}

#[derive(Clone, Copy)]
enum ToastAction {
    Settings(crate::lsp::LanguageAdapter),
    ShowWhitespace(usize),
    Update(usize),
    Retry(usize),
}

impl ToastAction {
    fn button(self, exiting: bool, p: Palette, cx: &Context<Viewer>) -> Stateful<Div> {
        let (id, label) = match self {
            Self::Settings(_) => ("open-server-settings", "Open Settings"),
            Self::Update(_) => ("update-remote", "Update"),
            Self::Retry(_) => ("retry-workspace", "Retry"),
            Self::ShowWhitespace(_) => ("reveal-indentation", "Show whitespace"),
        };
        let selected = matches!(self, Self::Update(_));
        if exiting {
            // Keep the same geometry without any focus or pointer handlers.
            let color = p.control_text(selected);
            let frame = button_frame(label, p).when(selected, |el| el.bg(rgb(p.tint)));
            return button_body(frame, label.into(), color, cx);
        }
        button(id, label, selected, p, cx, move |v, w, cx| match self {
            Self::Update(id) => {
                if v.toasts.showing(id, ToastKind::RemoteUpdate) {
                    v.refresh(cx);
                }
            }
            Self::Retry(id) => {
                if v.toasts.showing(id, ToastKind::RestoreError) {
                    v.retry_workspace(cx);
                }
            }
            Self::Settings(adapter) => v.reveal_server(adapter, w, cx),
            Self::ShowWhitespace(id) => v.reveal_indentation(id, cx),
        })
    }
}

fn with_action(
    body: Div,
    action: ToastAction,
    exiting: bool,
    p: Palette,
    cx: &Context<Viewer>,
) -> Div {
    body.gap_3()
        .child(row().justify_end().child(action.button(exiting, p, cx)))
}

impl ToastTarget {
    fn dismiss_button(self, p: Palette, cx: &Context<Viewer>) -> Stateful<Div> {
        control("dismiss-toast", false, p)
            .debug_selector(move || match self {
                Self::Review(id) => format!("Dismiss toast {id}"),
                Self::Server(_) => "Dismiss server toast".into(),
            })
            .hover_tooltip("Dismiss notification")
            .absolute()
            .right_0()
            .top(dp((Typography::BodySmall.style().line_height
                - DISMISS_SIZE)
                / 2.))
            .size(dp(DISMISS_SIZE))
            .child(
                Symbol::Close
                    .icon_at(p.text, 12)
                    .debug_selector(move || match self {
                        Self::Review(id) => format!("Dismiss icon {id}"),
                        Self::Server(_) => "Dismiss server icon".into(),
                    }),
            )
            .on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                match self {
                    Self::Review(id) => v.toasts.dismiss(id, cx.background_executor().now()),
                    Self::Server(adapter) if v.server_notices.current() == Some(adapter) => {
                        v.server_notices.dismiss(adapter, cx)
                    }
                    Self::Server(_) => return,
                }
                cx.notify();
            }))
    }

    fn card(self, card: Div, exiting: bool, cx: &Context<Viewer>) -> Stateful<Div> {
        let id = match self {
            Self::Review(id) => ("review-toast", id),
            Self::Server(adapter) => ("server-notice", adapter as usize),
        };
        card.id(id).when(!exiting, |s| {
            s.on_hover(cx.listener(move |v, over, _, cx| {
                match self {
                    Self::Review(id) => v.toasts.hover(id, *over),
                    Self::Server(adapter) => v.server_notices.hover(adapter, *over),
                }
                cx.notify();
            }))
        })
    }

    fn body(self, message: Div, exiting: bool, p: Palette, cx: &Context<Viewer>) -> Div {
        column()
            .relative()
            .w_full()
            .min_w_0()
            // Keep the same wrapping width while the close button is gone during exit.
            .child(message.pr(dp(DISMISS_SIZE + 4.)))
            .when(!exiting, |s| s.child(self.dismiss_button(p, cx)))
    }
}

// The attribution and editor prompt are laid out before the toasts. Share
// their clearance only within this frame so resizing never uses stale bounds.
#[derive(Clone)]
pub(super) struct ToastLayout {
    inset: Pixels,
    width: Pixels,
    gap: Pixels,
    bottom: Rc<Cell<Pixels>>,
}

impl ToastLayout {
    pub(super) fn new(viewport: Size<Pixels>, zoom: crate::zoom::Zoom) -> Self {
        let inset = zoom.px(16.);
        let width = zoom
            .px(352.)
            .min(viewport.width * 0.9)
            .min(viewport.width - inset * 2.)
            .max(px(1.));
        Self {
            inset,
            width,
            gap: zoom.px(8.),
            bottom: Rc::new(Cell::new(viewport.height - inset)),
        }
    }

    pub(super) fn avoid_children(&self, container: Div) -> Div {
        let layout = self.clone();
        container.on_children_prepainted(move |children, _, _| {
            for bounds in children {
                if bounds.left() < layout.inset + layout.width && bounds.right() > layout.inset {
                    layout
                        .bottom
                        .set(layout.bottom.get().min(bounds.top() - layout.gap));
                }
            }
        })
    }
}

struct ToastScroll {
    offset: Rc<Cell<Pixels>>,
    limit: Pixels,
    hit: Hitbox,
}

impl ToastScroll {
    fn offset(w: &mut Window, newest: usize) -> Rc<Cell<Pixels>> {
        w.with_global_id("toast-offset".into(), |id, w| {
            w.with_element_state(id, |old: Option<(usize, Rc<Cell<Pixels>>)>, _| {
                let (last, offset) = old.unwrap_or_default();
                if newest > last {
                    offset.set(px(0.));
                }
                (offset.clone(), (last.max(newest), offset))
            })
        })
    }

    fn listen(self, w: &mut Window) {
        let view = w.current_view();
        w.on_mouse_event(move |event: &ScrollWheelEvent, phase, w, cx| {
            if phase.bubble() && self.hit.should_handle_scroll(w) {
                let delta = event.delta.pixel_delta(px(20.)).y;
                self.offset
                    .set((self.offset.get() + delta).clamp(px(0.), self.limit));
                cx.stop_propagation();
                cx.notify(view);
            }
        });
    }
}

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
        let p = self.colors;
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
            .rounded(dp(HOVER_RADIUS))
            .bg(rgb(p.bg))
            .border(self.colors.border_width * entrance.scale)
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
            .child(TrackStyle::Rounded(HOVER_RADIUS).scrollbar("hover-bar", &scroll, p));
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
                                    .hover_tooltip(title)
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        if v.hover.generation == generation
                                            && v.definition_choices().and_then(|items| items.get(i))
                                                == Some(&target)
                                        {
                                            v.open_definition(target.clone(), w, cx);
                                        }
                                    }))
                                    .map(|button| self.scroll_button(button, &scroll))
                            })),
                    ),
            )
            .child(TrackStyle::Rounded(POPUP_RADIUS).scrollbar("definitions-bar", &scroll, p));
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

    fn toast_card(&self, frame: ToastFrame, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let id = frame.id;
        let target = ToastTarget::Review(id);
        let severity = match frame.kind {
            ToastKind::LoadProgress => {
                let message = row()
                    .min_w_0()
                    .gap_2()
                    .child(spinner(p.dim, 12))
                    .child(
                        label(frame.message, p.text)
                            .typography(Typography::BodySmall)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when_some(self.load_progress(), |row, (_, token)| {
                        row.child(
                            button(
                                ("cancel-comparison", id),
                                "Cancel",
                                false,
                                p,
                                cx,
                                move |v, w, cx| v.cancel_load(&token, w, cx),
                            )
                            .debug_selector(|| "Cancel comparison".into()),
                        )
                    });
                let card = self
                    .feedback_card(p)
                    .debug_selector(|| "Comparison progress toast".into())
                    .child(message);
                return target.card(card, frame.exiting, cx);
            }
            ToastKind::DefinitionProgress => {
                let message = row().min_w_0().gap_2().child(spinner(p.dim, 12)).child(
                    label(frame.message, p.text)
                        .min_w_0()
                        .typography(Typography::BodySmall)
                        .truncate(),
                );
                let card = self
                    .feedback_card(p)
                    .debug_selector(|| "Definition progress toast".into())
                    .child(target.body(message, frame.exiting, p, cx));
                return target.card(card, frame.exiting, cx);
            }
            ToastKind::RemoteUpdate => {
                let title = row()
                    .gap_2()
                    .child(Symbol::CloudDownload.icon_at(p.accent, 12))
                    .child(
                        label("Remote update available", p.text)
                            .typography(Typography::BodySmall)
                            .debug_selector(|| "Update title".into()),
                    );
                let body = target.body(title, frame.exiting, p, cx).gap_1().child(
                    label(frame.message, p.dim)
                        .debug_selector(|| "Update description".into())
                        .pl(dp(NOTICE_TEXT_INSET))
                        .typography(Typography::BodySmall)
                        .whitespace_normal(),
                );
                let content = with_action(
                    column().child(body),
                    ToastAction::Update(id),
                    frame.exiting,
                    p,
                    cx,
                );
                return target.card(self.feedback_card(p).child(content), frame.exiting, cx);
            }
            ToastKind::Error | ToastKind::RestoreError => Severity::Error,
            ToastKind::Success => Severity::Success,
            ToastKind::Warning
            | ToastKind::Definition
            | ToastKind::Filter
            | ToastKind::Indentation => Severity::Warning,
        };
        let message = notice(severity, frame.message, p, None)
            .when(frame.kind == ToastKind::Definition, |s| {
                s.debug_selector(|| "Definition notice".into())
            })
            .when(frame.kind == ToastKind::Filter, |s| {
                s.debug_selector(|| "Filter toast".into())
            });
        let body = target.body(message, frame.exiting, p, cx);
        let body = match frame.kind {
            ToastKind::Indentation => with_action(
                body.debug_selector(|| "Indentation toast".into()),
                ToastAction::ShowWhitespace(id),
                frame.exiting,
                p,
                cx,
            ),
            ToastKind::RestoreError => {
                with_action(body, ToastAction::Retry(id), frame.exiting, p, cx)
            }
            _ => body,
        };
        let card = self
            .feedback_card(p)
            .when_some(frame.flash, |card, intensity| {
                card.bg(rgb(flash_background(severity, p, intensity)))
            })
            .debug_selector(move || format!("{} toast {id}", severity.name()))
            .child(body);
        target.card(card, frame.exiting, cx)
    }

    pub(super) fn toast_stack(
        &self,
        server: Option<ServerToast>,
        toasts: Vec<ToastFrame>,
        layout: ToastLayout,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors.for_dialog();
        let mut cards = Vec::new();
        if let Some(frame) = server {
            let card = self
                .feedback_card(p)
                .debug_selector(|| "Server toast".into())
                .child(self.server_notice(frame, p, cx));
            cards.push((
                ToastTarget::Server(frame.adapter).card(card, frame.exiting, cx),
                frame.progress,
                ElementId::from(("server-slide", frame.adapter as usize)),
            ));
        }
        let newest = toasts
            .iter()
            .map(|frame| frame.id)
            .max()
            .unwrap_or_default();
        cards.extend(toasts.into_iter().map(|frame| {
            let key = ElementId::from(("review-toast", frame.id));
            let progress = frame.progress;
            (self.toast_card(frame, p, cx), progress, key)
        }));
        // Measure from the bottom up. Each card contributes its animated height
        // to the stack, keeping layout, pointer targets and painting together.
        canvas(
            move |_, w, cx| {
                let viewport = ToastViewport {
                    size: w.viewport_size(),
                    inset: layout.inset,
                    width: layout.width,
                    gap: layout.gap,
                    base: layout.bottom.get(),
                };
                let mut toasts = Vec::with_capacity(cards.len());
                let mut measured = Vec::with_capacity(cards.len());
                for (card, progress, key) in cards.into_iter().rev() {
                    let mut toast = card.w(layout.width).into_any_element();
                    let extent = toast.layout_as_root(
                        size(
                            AvailableSpace::Definite(layout.width),
                            AvailableSpace::MinContent,
                        ),
                        w,
                        cx,
                    );
                    // Preserve the slide destination across a reversal or an earlier exit below.
                    let above = viewport.above_feedback(measured.len());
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
                    measured.push(MeasuredToast {
                        height: extent.height,
                        progress,
                        clipped,
                    });
                    toasts.push(toast);
                }
                let offset = ToastScroll::offset(w, newest);
                let stack = viewport.place(&measured, offset.get());
                offset.set(stack.offset);
                let mut elements = Vec::with_capacity(toasts.len());
                for (mut toast, placement) in toasts.into_iter().zip(stack.placements) {
                    let mask = placement.clip.map(|bounds| ContentMask { bounds });
                    w.with_content_mask(mask.clone(), |w| {
                        toast.prepaint_at(placement.origin, w, cx);
                    });
                    elements.push((toast, mask));
                }
                let scroll = (stack.limit > px(0.)).then(|| ToastScroll {
                    offset,
                    limit: stack.limit,
                    hit: w.insert_hitbox(stack.bounds, HitboxBehavior::Normal),
                });
                (elements, scroll)
            },
            |_, (mut elements, scroll), w, cx| {
                if let Some(scroll) = scroll {
                    scroll.listen(w);
                }
                for (element, mask) in elements.iter_mut().rev() {
                    w.with_content_mask(mask.take(), |w| element.paint(w, cx));
                }
            },
        )
        .absolute()
        .size(px(0.))
    }

    fn server_notice(&self, frame: ServerToast, p: Palette, cx: &Context<Self>) -> Div {
        let adapter = frame.adapter;
        let name = adapter.name();
        let (selector, body) = match frame.message {
            ServerMessage::Installing => (
                "Installing language server",
                label(format!("Installing {name} language server…"), p.text)
                    .typography(Typography::BodySmall)
                    .whitespace_normal(),
            ),
            ServerMessage::Installed => (
                "Installed language server",
                notice(
                    Severity::Success,
                    format!("{name} language server installed").into(),
                    p,
                    None,
                ),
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
        let body = ToastTarget::Server(adapter)
            .body(body, frame.exiting, p, cx)
            .debug_selector(move || selector.into());
        with_action(body, ToastAction::Settings(adapter), frame.exiting, p, cx)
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
            Status::Available | Status::Checking if swift => ("Checking…".into(), None),
            Status::Missing if swift => ("Swift toolchain unavailable".into(), None),
            Status::Removed if swift => ("Disabled".into(), Some("Enable")),
            Status::Missing if install.installed_before => {
                ("Server unavailable".into(), Some("Reinstall"))
            }
            Status::Missing => ("No installed server found".into(), Some("Install")),
            Status::Available if install.installed_before => {
                ("Checks on first use".into(), Some("Reinstall"))
            }
            Status::Available if adapter == crate::lsp::LanguageAdapter::Go => {
                ("Installs on first use with Go".into(), Some("Install"))
            }
            Status::Available => ("Installs on first use".into(), Some("Install")),
            Status::Ready(tools) if !tools.managed => {
                (format!("System · {}", tools.version), Some("Disable"))
            }
            Status::Ready(tools) => (format!("Version {}", tools.version), Some("Remove")),
            Status::Checking => ("Checking…".into(), Some("Remove")),
            Status::Installing(stage) => (format!("{stage}…"), Some("Remove")),
            Status::Removed => ("Disabled".into(), Some("Reinstall")),
            Status::Failed(_) => ("Installation failed".into(), Some("Retry")),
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
                    .typography(Typography::BodySmall)
                    .truncate(),
            )
            .child(
                self.fitted_label(&detail, Typography::BodyCompact, p.dim, w)
                    .w_full()
                    .h(dp(Typography::BodyCompact.style().line_height))
                    .debug_selector(|| selector("Language server version")),
            )
            .id(("server-details", adapter as usize))
            .hover_tooltip(format!("{} · {detail}", adapter.id()));
        let removing = matches!(
            install.status,
            Status::Ready(_) | Status::Checking | Status::Installing(_)
        );
        let header = row()
            .w_full()
            .gap_2()
            .child(details)
            .when_some(action, |row, action| {
                row.child(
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
                    .when(removing, |b| b.text_color(rgb(p.error())))
                    .debug_selector(|| selector("Language server action"))
                    .map(|button| self.scroll_button(button, &self.settings_scroll)),
                )
            });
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
    fn toast_flash_matches_the_message_and_theme(cx: &mut TestAppContext) {
        use crate::theme::{Palette, mix};
        use crate::viewer::{ToastFrame, ToastKind};

        let data = tempfile::tempdir().unwrap();
        cx.update(gpui_component::init);
        let cx = cx.add_empty_window();
        let view = cx.update(|w, cx| cx.new(|cx| Viewer::new(data.path().into(), w, cx)));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                for theme in ["GitHub Light", "GitHub Dark", "Solarized Dark"] {
                    let p = Palette::new(theme, false).for_dialog();
                    let amber = if p.dark { 0xffb15a } else { 0xffae39 };
                    for (kind, tint) in [
                        (ToastKind::Warning, amber),
                        (ToastKind::Definition, amber),
                        (ToastKind::Success, p.success()),
                        (ToastKind::Error, p.error()),
                    ] {
                        let frame = ToastFrame {
                            kind,
                            id: 1,
                            message: "Test".into(),
                            flash: Some(1.),
                            progress: 1.,
                            exiting: false,
                        };
                        let mut card = v.toast_card(frame, p, cx);
                        assert_eq!(
                            card.style().background,
                            Some(gpui::rgb(mix(p.panel, tint, 22)).into()),
                            "{theme} {kind:?}",
                        );
                    }
                }
            })
        });
    }

    #[gpui::test]
    fn tooltips_follow_the_editor_while_floating_controls_use_dialog_colors(
        cx: &mut TestAppContext,
    ) {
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
                        gpui::rgb(v.colors.bg).into()
                    );
                    let mut button =
                        super::ToastAction::Settings(crate::lsp::LanguageAdapter::Python)
                            .button(false, dialog, cx);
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
            preferences: crate::store::Preferences {
                repo: data.path().into(),
                ..Default::default()
            },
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
