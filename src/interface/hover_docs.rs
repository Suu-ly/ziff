use super::*;
use crate::hover::document::{DocBlock, Paragraph, Span};
use gpui_component::text::TextView;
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

impl Viewer {
    pub(super) fn hover_document(
        &self,
        key: String,
        block: &DocBlock,
        w: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let p = self.colors;
        match block {
            DocBlock::Paragraph { text, heading } => {
                let size = heading.map_or(12., |level| (19. - level as f32).max(12.));
                self.hover_paragraph(key, text, size, w, cx)
                    .into_any_element()
            }
            DocBlock::Quote(blocks) => column()
                .pl_2()
                .gap_1()
                .border_l_1()
                .border_color(rgb(p.border))
                .children(
                    blocks
                        .iter()
                        .enumerate()
                        .map(|(i, b)| self.hover_document(format!("{key}-{i}"), b, w, cx)),
                )
                .into_any_element(),
            DocBlock::List(items) => column()
                .gap_1()
                .children(items.iter().enumerate().map(|(i, (marker, blocks))| {
                    row()
                        .items_start()
                        .gap_2()
                        .child(label(marker.clone(), p.token(0)))
                        .child(column().min_w_0().flex_1().gap_1().children(
                            blocks.iter().enumerate().map(|(j, b)| {
                                self.hover_document(format!("{key}-{i}-{j}"), b, w, cx)
                            }),
                        ))
                }))
                .into_any_element(),
            DocBlock::Code(lines) => self.hover_code_block(lines).into_any_element(),
            DocBlock::Table { align, rows } => column()
                .w_full()
                .children(rows.iter().enumerate().map(|(i, cells)| {
                    row()
                        .items_start()
                        .border_b_1()
                        .border_color(rgb(p.border))
                        .children(cells.iter().enumerate().map(|(j, cell)| {
                            let alignment = align.get(j);
                            div().flex_1().min_w_0().p_1().child(
                                self.hover_paragraph(format!("{key}-{i}-{j}"), cell, 12., w, cx)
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
            DocBlock::Markdown(raw) => {
                TextView::markdown(SharedString::from(key), raw.clone(), w, cx)
                    .selectable(true)
                    .text_color(rgb(p.token(0)))
                    .text_size(dp(12.))
                    .into_any_element()
            }
        }
    }

    fn hover_paragraph(
        &self,
        key: String,
        paragraph: &Paragraph,
        size: f32,
        w: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let selection = w.use_keyed_state(SharedString::from(key.clone()), cx, |_, cx| {
            ProseSelection {
                anchor: 0,
                caret: 0,
                focus: cx.focus_handle(),
            }
        });
        let selected = selection.read(cx).range();
        let mut flow = div()
            .id(SharedString::from(key))
            .track_focus(&selection.read(cx).focus)
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            .min_w_0()
            .font_family(self.state.interface_font.family())
            .text_size(dp(size))
            .line_height(dp(size + 4.))
            .text_color(rgb(self.colors.token(0)));
        if !selected.is_empty() {
            let copy: SharedString = paragraph.text[selected.clone()].to_owned().into();
            flow = flow
                .on_action(move |_: &gpui_component::input::Copy, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                })
                .on_action(|_: &MenuCopy, w, cx| {
                    w.dispatch_action(Box::new(gpui_component::input::Copy), cx)
                });
        }
        // Group adjacent marked fragments at Unicode line-break opportunities. A backtick
        // boundary alone must not separate a word from its following punctuation.
        let mut start = 0;
        let mut span_index = 0;
        for (end, _) in linebreaks(&paragraph.text) {
            let hard_break = paragraph.text[start..end].ends_with('\n');
            let word_end = end - usize::from(hard_break);
            let mut word = row().max_w_full().min_w_0();
            while let Some(span) = paragraph.spans.get(span_index) {
                let part = start.max(span.range.start)..word_end.min(span.range.end);
                if !part.is_empty() {
                    let text = &paragraph.text[part.clone()];
                    word = word.child(self.hover_fragment(text, part, span, &selection, cx));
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
        selection: &Entity<ProseSelection>,
        cx: &App,
    ) -> Div {
        let p = self.colors;
        let marks = &span.marks;
        let selected = selection.read(cx).range();
        let intersection = selected.start.max(range.start)..selected.end.min(range.end);
        let highlights = (!intersection.is_empty()).then(|| {
            (
                intersection.start - range.start..intersection.end - range.start,
                HighlightStyle {
                    background_color: Some(rgb(p.tint).into()),
                    ..Default::default()
                },
            )
        });
        let start = range.start;
        let end = range.end;
        let text = StyledText::new(text.to_owned()).with_highlights(highlights);
        let layout = text.layout().clone();
        let index_at =
            move |point| range.start + layout.index_for_position(point).unwrap_or_else(|edge| edge);
        let (down, drag) = (selection.clone(), selection.clone());
        let hit = index_at.clone();
        let mut fragment = div()
            .debug_selector(move || format!("Hover fragment {start}"))
            .min_w_0()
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
                down.update(cx, |s, _| {
                    s.anchor = hit(event.position);
                    s.caret = s.anchor;
                    w.focus(&s.focus);
                });
                w.refresh();
            })
            .on_mouse_move(move |event, w, cx| {
                if event.pressed_button == Some(MouseButton::Left)
                    && drag.read(cx).focus.is_focused(w)
                {
                    let index = index_at(event.position);
                    if index != drag.read(cx).caret {
                        drag.update(cx, |s, _| s.caret = index);
                        w.refresh();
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
