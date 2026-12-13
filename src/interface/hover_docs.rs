use super::*;
use crate::hover::document::{DocBlock, Paragraph, Span};
use markdown::mdast::AlignKind;
use unicode_linebreak::linebreaks;

struct ProseSelection {
    anchor: usize,
    caret: usize,
    focus: FocusHandle,
}

impl ProseSelection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
}

// Store one byte range for the card so a drag can cross styled spans and paragraphs.
struct Prose {
    selection: Entity<ProseSelection>,
    text: String,
}

impl Viewer {
    pub(super) fn hover_body(&self, w: &mut Window, cx: &mut App) -> (Pixels, Stateful<Div>) {
        let id = self.hover.generation as usize;
        let selection = w.use_keyed_state(("hover-selection", id), cx, |_, cx| ProseSelection {
            anchor: 0,
            caret: 0,
            focus: cx.focus_handle(),
        });
        // Ask GPUI for the unconstrained intrinsic size once per response and font setting.
        // Measure a separate tree so the visible one is laid out only at the final width.
        let key = SharedString::from(format!(
            "hover-width-{id}-{:?}-{}-{}",
            self.state.interface_font,
            self.state.code_font,
            self.state.zoom.factor()
        ));
        let width = w.use_keyed_state(key, cx, |w, cx| {
            let mut content = self.hover_blocks(&selection, cx).0.into_any_element();
            let max = AvailableSpace::MaxContent;
            content.layout_as_root(size(max, max), w, cx).width.ceil()
        });
        let (content, text) = self.hover_blocks(&selection, cx);
        let state = selection.read(cx);
        let mut body = content.id(("hover-body", id)).track_focus(&state.focus);
        if let Some(copy) = text.get(state.range()).filter(|s| !s.is_empty()) {
            let copy = copy.to_owned();
            body = body
                .on_action(move |_: &gpui_component::input::Copy, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                })
                .on_action(|_: &MenuCopy, w, cx| {
                    w.dispatch_action(Box::new(gpui_component::input::Copy), cx)
                });
        }
        (*width.read(cx), body)
    }

    fn hover_blocks(&self, selection: &Entity<ProseSelection>, cx: &App) -> (Div, String) {
        let mut prose = Prose {
            selection: selection.clone(),
            text: String::new(),
        };
        let content =
            column()
                .gap_2()
                .flex_shrink_0()
                .min_w_0()
                .children(self.hover.content.iter().map(|block| {
                    let element = self.hover_document(block, &mut prose, cx);
                    if matches!(block, DocBlock::Code(_)) {
                        element
                    } else {
                        div()
                            .w_full()
                            .debug_selector(|| "Hover documentation".into())
                            .child(element)
                            .into_any_element()
                    }
                }));
        (content, prose.text)
    }

    fn hover_document(&self, block: &DocBlock, prose: &mut Prose, cx: &App) -> AnyElement {
        let p = self.colors;
        match block {
            DocBlock::Paragraph { text, heading } => {
                let size = heading.map_or(12., |level| (19. - level as f32).max(12.));
                self.hover_paragraph(text, size, prose, cx)
                    .into_any_element()
            }
            DocBlock::Quote(blocks) => column()
                .pl_2()
                .gap_1()
                .border_l_1()
                .border_color(rgb(p.border))
                .children(blocks.iter().map(|b| self.hover_document(b, prose, cx)))
                .into_any_element(),
            DocBlock::List(items) => {
                column()
                    .gap_1()
                    .children(items.iter().map(|(marker, blocks)| {
                        prose.text.push_str(marker);
                        prose.text.push(' ');
                        row()
                            .items_start()
                            .gap_2()
                            .child(label(marker.clone(), p.token(0)).line_height(dp(18.)))
                            .child(
                                column().min_w_0().flex_1().gap_1().children(
                                    blocks.iter().map(|b| self.hover_document(b, prose, cx)),
                                ),
                            )
                    }))
                    .into_any_element()
            }
            DocBlock::Code(lines) => self.hover_code_block(lines).into_any_element(),
            DocBlock::Table { align, rows } => column()
                .w_full()
                .children(rows.iter().map(|cells| {
                    row()
                        .items_start()
                        .border_b_1()
                        .border_color(rgb(p.border))
                        .children(cells.iter().enumerate().map(|(j, cell)| {
                            let alignment = align.get(j);
                            div().flex_1().min_w_0().p_1().child(
                                self.hover_paragraph(cell, 12., prose, cx)
                                    .when(alignment == Some(&AlignKind::Center), |s| {
                                        s.justify_center()
                                    })
                                    .when(alignment == Some(&AlignKind::Right), |s| {
                                        s.justify_end()
                                    }),
                            )
                        }))
                }))
                .into_any_element(),
            DocBlock::Rule => div().h(px(1.)).bg(rgb(p.border)).into_any_element(),
        }
    }

    fn hover_paragraph(
        &self,
        paragraph: &Paragraph,
        size: f32,
        prose: &mut Prose,
        cx: &App,
    ) -> Div {
        let offset = prose.text.len();
        prose.text.push_str(&paragraph.text);
        prose.text.push('\n');
        let mut flow = div()
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            .min_w_0()
            .font_family(self.state.interface_font.family())
            .text_size(dp(size))
            .line_height(dp(size * 1.5))
            .text_color(rgb(self.colors.token(0)));
        // Group adjacent marked fragments at Unicode line-break opportunities. A backtick
        // boundary alone must not separate a word from its following punctuation.
        let mut start = 0;
        let mut span_index = 0;
        for (end, _) in linebreaks(&paragraph.text) {
            let hard_break = paragraph.text[start..end].ends_with('\n');
            let word_end = end - usize::from(hard_break);
            let mut word = row().max_w_full().flex_shrink_0();
            while let Some(span) = paragraph.spans.get(span_index) {
                let part = start.max(span.range.start)..word_end.min(span.range.end);
                if !part.is_empty() {
                    let text = &paragraph.text[part.clone()];
                    word = word.child(self.hover_fragment(
                        text,
                        part,
                        span,
                        offset,
                        &prose.selection,
                        cx,
                    ));
                }
                if span.range.end > end {
                    break;
                }
                span_index += 1;
                if span.range.end == end {
                    break;
                }
            }
            if word_end > start {
                flow = flow.child(word);
            }
            if hard_break {
                flow = flow.child(div().w_full().h_0());
            }
            start = end;
        }
        flow
    }

    fn hover_fragment(
        &self,
        text: &str,
        range: Range<usize>,
        span: &Span,
        offset: usize,
        selection: &Entity<ProseSelection>,
        cx: &App,
    ) -> Div {
        let p = self.colors;
        let marks = &span.marks;
        let selected = selection.read(cx).range();
        let absolute = offset + range.start..offset + range.end;
        let intersection = selected.start.max(absolute.start)..selected.end.min(absolute.end);
        let highlights = (!intersection.is_empty()).then(|| {
            (
                intersection.start - absolute.start..intersection.end - absolute.start,
                HighlightStyle {
                    color: Some(rgb(p.on_accent).into()),
                    background_color: Some(rgb(p.accent).into()),
                    ..Default::default()
                },
            )
        });
        let start = range.start;
        let end = range.end;
        let text = StyledText::new(text.to_owned()).with_highlights(highlights);
        let layout = text.layout().clone();
        let index_at = move |point| {
            absolute.start + layout.index_for_position(point).unwrap_or_else(|edge| edge)
        };
        let (down, drag) = (selection.clone(), selection.clone());
        let hit = index_at.clone();
        let mut fragment = div()
            .debug_selector(move || format!("Hover fragment {start}"))
            .flex_shrink_0()
            .max_w_full()
            .cursor_text()
            .when(marks.code, |s| {
                s.font_family(self.state.code_font.clone())
                    .text_color(rgb(p.code_text))
                    .bg(rgb(crate::theme::mix(p.bg, p.code_text, 9)))
                    .py(dp(1.))
                    .when(start == span.range.start, |s| {
                        s.pl(dp(3.)).rounded_l(dp(3.))
                    })
                    .when(end == span.range.end, |s| s.pr(dp(3.)).rounded_r(dp(3.)))
            })
            .when(marks.bold, |s| s.font_weight(FontWeight::BOLD))
            .when(marks.italic, |s| s.italic())
            .when(marks.strike, |s| s.line_through())
            .on_mouse_down(MouseButton::Left, move |event, w, cx| {
                down.update(cx, |s, cx| {
                    s.anchor = hit(event.position);
                    s.caret = s.anchor;
                    w.focus(&s.focus);
                    cx.notify();
                });
            })
            .on_mouse_move(move |event, w, cx| {
                if event.pressed_button == Some(MouseButton::Left)
                    && drag.read(cx).focus.is_focused(w)
                {
                    let index = index_at(event.position);
                    if index != drag.read(cx).caret {
                        drag.update(cx, |s, cx| {
                            s.caret = index;
                            cx.notify();
                        });
                    }
                }
            })
            .child(text);
        if let Some(url) = &marks.link {
            let url = url.clone();
            let state = selection.clone();
            fragment = fragment.underline().cursor_pointer().on_mouse_up(
                MouseButton::Left,
                move |_, w, cx| {
                    let s = state.read(cx);
                    if s.focus.is_focused(w) && s.range().is_empty() {
                        cx.open_url(&url);
                    }
                },
            );
        }
        fragment
    }
}

#[cfg(test)]
mod tests {
    use super::Viewer;
    use gpui::{
        Context, Entity, IntoElement, MouseButton, Render, Window, div, point, prelude::*, px, size,
    };
    struct Card(Entity<Viewer>);
    impl Render for Card {
        fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("hover-test")
                .key_context("Review")
                .size_full()
                .child(
                    self.0
                        .update(cx, |v, cx| v.hover_card(w, cx).into_any_element()),
                )
        }
    }

    #[gpui::test]
    fn documentation_fits_content_and_copies_styled_unicode(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        crate::store::State {
            repo: data.path().into(),
            ..Default::default()
        }
        .save(data.path())
        .unwrap();
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::fonts::register(cx).unwrap();
            crate::bind_review_keys(cx);
        });
        let (card, cx) =
            cx.add_window_view(|w, cx| Card(cx.new(|cx| Viewer::new(data.path().into(), w, cx))));
        cx.simulate_resize(size(px(760.), px(550.)));
        cx.run_until_parked();
        let show = |cx: &mut gpui::VisualTestContext, text: &str| {
            cx.update(|w, cx| {
                let v = card.read(cx).0.clone();
                v.update(cx, |v, _| {
                    v.hover.reset();
                    v.hover.anchor = point(px(20.), px(20.));
                    v.hover.content = crate::hover::blocks(text).into();
                });
                w.refresh();
            });
            cx.run_until_parked();
            if text == "Hello" {
                let fragment = cx.debug_bounds("Hover fragment 0").unwrap();
                assert!(
                    fragment.size.height <= px(20.),
                    "unexpected wrap during entry {fragment:?}"
                );
            }
            cx.executor()
                .advance_clock(crate::motion::ENTRANCE_DURATION);
            cx.update(|w, _| w.refresh());
            cx.run_until_parked();
            cx.debug_bounds("Symbol information").unwrap()
        };
        let short = show(cx, "Hello");
        let first = cx.debug_bounds("Hover fragment 0").unwrap();
        assert!(
            short.size.width < px(124.) && short.size.width >= first.size.width + px(25.),
            "{short:?} {first:?}"
        );
        assert_eq!(first.size.height, px(18.));
        cx.update(|w, cx| {
            let view = card.read(cx).0.clone();
            view.update(cx, |v, cx| v.change_zoom(1, w, cx));
        });
        cx.run_until_parked();
        assert!(show(cx, "Hello").size.width > short.size.width);
        cx.update(|w, cx| {
            let view = card.read(cx).0.clone();
            view.update(cx, |v, cx| v.change_zoom(0, w, cx));
        });
        let formatted = show(cx, "α 🦀 **βeta**");
        assert!(
            formatted.size.width > short.size.width && formatted.size.width < px(220.),
            "{formatted:?}"
        );
        let start = cx.debug_bounds("Hover fragment 0").unwrap();
        let end = cx.debug_bounds("Hover fragment 8").unwrap();
        let a = point(start.left() + px(0.2), start.center().y);
        let b = point(end.right() - px(0.2), end.center().y);
        cx.simulate_mouse_down(a, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(b, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(b, MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some("α 🦀 βeta")
        );
        let signature = show(cx, "~~~rust\nlet x = 1;\n~~~");
        assert!(
            signature.size.width > short.size.width && signature.size.width < px(220.),
            "{signature:?}"
        );
        let list = show(cx, "- Hello\n- **Hi**");
        assert!(
            list.size.width > short.size.width && list.size.width < px(220.),
            "{list:?}"
        );
        let table = show(cx, "a | b\n---|---\nleft | right");
        assert!(
            table.size.width > short.size.width && table.size.width < px(220.),
            "{table:?}"
        );
        let unbroken = show(cx, &"x".repeat(120));
        let fragment = cx.debug_bounds("Hover fragment 0").unwrap();
        assert!(
            fragment.right() <= unbroken.right() && fragment.size.height > px(18.),
            "{fragment:?} in {unbroken:?}"
        );
        let long = show(cx, &"wrapped text ".repeat(100));
        assert_eq!(long.size.width, px(440.));
        assert!(long.size.height <= px(248.));
        let before = cx.debug_bounds("Hover fragment 0").unwrap();
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: long.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-10.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let grab = point(long.right() - px(6.), long.top() + px(14.));
        let finish = point(grab.x, long.bottom() - px(2.));
        cx.simulate_mouse_move(grab, None, Default::default());
        cx.run_until_parked();
        cx.simulate_mouse_down(grab, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(finish, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(finish, MouseButton::Left, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("Symbol information").unwrap(), long);
        assert!(cx.debug_bounds("Hover fragment 0").unwrap().top() < before.top());
        cx.simulate_resize(size(px(300.), px(400.)));
        cx.run_until_parked();
        let narrow = cx.debug_bounds("Symbol information").unwrap();
        assert!(narrow.size.width <= px(284.) && narrow.size.height <= px(180.));
    }
}
