mod layout;
use super::*;
use crate::hover::document::{DocBlock, Paragraph, Span};
use layout::{Decoration, Document};
use markdown::mdast::AlignKind;
use std::{cell::Cell, rc::Rc};
use unicode_linebreak::linebreaks;

// Markdown has its own six heading levels. H5 shares the UI's 14/20 metrics.
fn paragraph_style(element: Div, heading: Option<u8>) -> Div {
    match heading {
        None => element.typography(Typography::BodySmall),
        Some(5) => element.typography(Typography::BodyMedium),
        Some(level) => {
            let size = 19. - f32::from(level);
            element.text_size(dp(size)).line_height(dp(size * 1.5))
        }
    }
}

struct ProseSelection {
    viewer: WeakEntity<Viewer>,
    generation: u64,
    anchor: usize,
    caret: usize,
    focus: FocusHandle,
    capture: selection_scroll::DragCapture,
}

impl ProseSelection {
    fn current(&self, cx: &App) -> bool {
        self.viewer.upgrade().is_some_and(|view| {
            let hover = &view.read(cx).hover;
            hover.generation == self.generation && !hover.content.is_empty()
        })
    }

    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
}

// Each edge has 0.75 rem of padding and a one-pixel border.
pub(super) fn content_inset(w: &Window) -> Pixels {
    w.rem_size() * 0.75 + border_width(w)
}

#[derive(PartialEq)]
struct LayoutSettings {
    max_width: Pixels,
    rem: Pixels,
    pixel_ratio: f32,
    interface_font: InterfaceFont,
    code_font: String,
    theme: String,
    dark: bool,
    colors: crate::theme::InterfaceColors,
}

struct CachedLayout {
    settings: LayoutSettings,
    layout: Rc<layout::Layout>,
}

impl Viewer {
    pub(super) fn hover_layout(
        &self,
        max_width: Pixels,
        w: &mut Window,
        cx: &mut App,
    ) -> Rc<layout::Layout> {
        let settings = LayoutSettings {
            max_width,
            rem: w.rem_size(),
            pixel_ratio: w.scale_factor(),
            interface_font: self.state.interface_font,
            code_font: self.state.code_font.clone(),
            theme: self.state.theme.clone(),
            dark: self.colors.dark,
            colors: self.preview_colors(),
        };
        let key = ("hover-layout", self.hover.generation as usize);
        w.with_global_id(key.into(), |id, w| {
            w.with_element_state(id, |previous: Option<CachedLayout>, w| {
                let cached = previous
                    .filter(|c| c.settings == settings)
                    .unwrap_or_else(|| {
                        let mut doc = Document::default();
                        let tree = self.hover_blocks(&mut doc);
                        let layout = Rc::new(doc.finish(tree, max_width, w, cx));
                        CachedLayout { settings, layout }
                    });
                (cached.layout.clone(), cached)
            })
        })
    }

    pub(super) fn hover_body(
        &self,
        layout: Rc<layout::Layout>,
        scale: f32,
        scroll: ScrollHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let generation = self.hover.generation;
        let viewer = cx.weak_entity();
        let id = generation as usize;
        let selection = w.use_keyed_state(("hover-selection", id), cx, |w, cx| {
            let focus = cx.focus_handle();
            ProseSelection {
                viewer,
                generation,
                anchor: 0,
                caret: 0,
                capture: selection_scroll::DragCapture::new(&focus, w, cx),
                focus,
            }
        });
        let state = selection.read(cx);
        let selected = state.range();
        let origin = Rc::new(Cell::new(Point::default()));
        let mut body = div()
            .relative()
            .flex_shrink_0()
            .w(layout.size.width * scale)
            .h(layout.size.height * scale)
            .id(("hover-body", id))
            .track_focus(&state.focus)
            .children(layout.boxes.iter().map(|(bounds, decoration)| {
                let rect = div()
                    .absolute()
                    .left(bounds.left() * scale)
                    .top(bounds.top() * scale)
                    .w(bounds.size.width * scale)
                    .h(bounds.size.height * scale);
                match decoration {
                    Decoration::Documentation => {
                        rect.debug_selector(|| "Hover documentation".into())
                    }
                    Decoration::Signature => rect.debug_selector(|| "Hover signature".into()),
                    Decoration::Quote => rect
                        .border_l(self.colors.border_width * scale)
                        .border_color(rgb(self.colors.border)),
                    Decoration::Row => rect
                        .border_b(self.colors.border_width * scale)
                        .border_color(rgb(self.colors.border)),
                    Decoration::Rule => rect.bg(rgb(self.colors.border)),
                    Decoration::Fragment {
                        start,
                        code,
                        left,
                        right,
                        link,
                        line,
                    } => {
                        let start = *start;
                        let line = *line;
                        let layout = layout.clone();
                        let origin = origin.clone();
                        let hit = move |pos: Point<Pixels>| {
                            layout.lines[line].index_at((pos - origin.get()) / scale)
                        };
                        let rect = rect
                            .debug_selector(move || format!("Hover fragment {start}"))
                            .when(*code, |s| {
                                s.bg(rgb(self.colors.surface(Surface::INLINE_CODE)))
                                    .when(*left, |s| s.rounded_l(dp(3.)))
                                    .when(*right, |s| s.rounded_r(dp(3.)))
                            });
                        return selectable(
                            rect,
                            &selection,
                            link.as_deref().map(|url| (start, url)),
                            hit,
                        );
                    }
                }
                .into_any_element()
            }));
        if let Some(copy) = layout.text.get(selected.clone()).filter(|s| !s.is_empty()) {
            let copy = copy.to_owned();
            body = body
                .on_action(
                    cx.listener(move |v, _: &gpui_component::input::Copy, _, cx| {
                        if v.hover.generation == generation {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        }
                    }),
                )
                .on_action(|_: &MenuCopy, w, cx| {
                    w.dispatch_action(Box::new(gpui_component::input::Copy), cx)
                });
        }
        let p = self.colors;
        // During prepaint the element offset includes the panel origin and scroll.
        // Add the exact scaled inset here to avoid rounding the padding or each word.
        let inset = content_inset(w) * scale;
        body = body.child(
            canvas(
                move |_, w, _| {
                    let at = w.element_offset() + point(inset, inset);
                    origin.set(at);
                    at
                },
                move |_, at, w, cx| {
                    layout.paint(at, scale, selected, p, w, cx);
                    let moving = selection.clone();
                    selection.read(cx).capture.listen(w, move |pointer, _, cx| {
                        if !moving.read(cx).current(cx) {
                            return;
                        }
                        // Keep the panel open when the pointer crosses its boundary.
                        cx.stop_propagation();
                        let viewport = scroll.bounds();
                        let mut pos = pointer;
                        pos.y = pos.y.clamp(viewport.top(), viewport.bottom());
                        if let Some((index, height)) = layout.nearest_prose((pos - at) / scale) {
                            let delta =
                                crate::selection::drag_scroll(viewport, pointer.y, height * scale);
                            if selection_scroll::scroll_by(&scroll, delta)
                                || index != moving.read(cx).caret
                            {
                                moving.update(cx, |s, cx| {
                                    s.caret = index;
                                    cx.notify();
                                });
                            }
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        );
        body
    }

    fn hover_blocks(&self, prose: &mut Document) -> Div {
        let p = self.colors;
        column()
            .w_full()
            .gap_2()
            .flex_shrink_0()
            .min_w_0()
            .font_family(self.state.interface_font.family())
            .text_color(rgb(p.dim))
            .children(self.hover.content.iter().map(|block| {
                let element = self.hover_document(block, prose, p);
                if matches!(block, DocBlock::Code(_)) {
                    element
                } else {
                    prose.record(div().w_full().child(element), Decoration::Documentation)
                }
            }))
    }

    fn hover_document(&self, block: &DocBlock, prose: &mut Document, p: Palette) -> AnyElement {
        match block {
            DocBlock::Paragraph { text, heading } => self
                .hover_paragraph(text, *heading, prose)
                .into_any_element(),
            DocBlock::Quote(blocks) => {
                let quote = column()
                    .pl_2()
                    .gap_1()
                    .border_l(p.border_width)
                    .border_color(rgb(p.border))
                    .children(blocks.iter().map(|b| self.hover_document(b, prose, p)));
                prose.record(quote, Decoration::Quote)
            }
            DocBlock::List(items) => {
                // Reserve a hanging indent. A zero-basis flex sibling can cause GPUI
                // to measure every word in the list at zero width during wrapping.
                let digits = items
                    .iter()
                    .map(|(marker, _)| marker.chars().count())
                    .max()
                    .unwrap_or(1);
                let indent = dp(8. * digits as f32 + 8.);
                column()
                    .w_full()
                    .gap_1()
                    .children(items.iter().map(|(marker, blocks)| {
                        prose.text.push_str(marker);
                        prose.text.push(' ');
                        column()
                            .w_full()
                            .relative()
                            .pl(indent)
                            .gap_1()
                            .child(
                                div()
                                    .typography(Typography::BodySmall)
                                    .child(prose.label(marker.clone()))
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .whitespace_nowrap(),
                            )
                            .children(blocks.iter().map(|b| self.hover_document(b, prose, p)))
                    }))
                    .into_any_element()
            }
            DocBlock::Code(lines) => {
                let block = column()
                    .w_full()
                    .font_family(self.state.code_font.clone())
                    .text_color(rgb(p.text))
                    .typography(Typography::Code)
                    .children(lines.iter().map(|line| prose.signature(line, p)));
                prose.record(block, Decoration::Signature)
            }
            DocBlock::Table { align, rows } => column()
                .w_full()
                .children(rows.iter().map(|cells| {
                    let row = row()
                        .items_start()
                        .border_b(p.border_width)
                        .border_color(rgb(p.border))
                        .children(cells.iter().enumerate().map(|(j, cell)| {
                            let alignment = align.get(j);
                            div().flex_1().min_w_0().p_1().child(
                                self.hover_paragraph(cell, None, prose)
                                    .when(alignment == Some(&AlignKind::Center), |s| {
                                        s.justify_center()
                                    })
                                    .when(alignment == Some(&AlignKind::Right), |s| {
                                        s.justify_end()
                                    }),
                            )
                        }));
                    prose.record(row, Decoration::Row)
                }))
                .into_any_element(),
            DocBlock::Rule => prose.record(div().h(p.border_width), Decoration::Rule),
        }
    }

    fn hover_paragraph(
        &self,
        paragraph: &Paragraph,
        heading: Option<u8>,
        prose: &mut Document,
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
            .map(|element| paragraph_style(element, heading));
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
                    word = word.child(self.hover_fragment(text, part, span, offset, prose));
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
        prose: &mut Document,
    ) -> AnyElement {
        let marks = &span.marks;
        let start = range.start;
        let left = start == span.range.start;
        let right = range.end == span.range.end;
        let (line, text) = prose.fragment(text, offset + start);
        let fragment = div()
            .flex_shrink_0()
            .max_w_full()
            .when(marks.code, |s| {
                s.font_family(self.state.code_font.clone())
                    .text_color(rgb(self.colors.text))
                    .py(dp(1.))
                    .when(left, |s| s.pl(dp(3.)))
                    .when(right, |s| s.pr(dp(3.)))
            })
            .when(marks.bold, |s| s.font_weight(FontWeight::BOLD))
            .when(marks.italic, |s| s.italic())
            .when(marks.strike, |s| s.line_through())
            .when(marks.link.is_some(), |s| s.underline())
            .child(text);
        prose.record(
            fragment,
            Decoration::Fragment {
                start,
                code: marks.code,
                left,
                right,
                link: marks.link.clone(),
                line,
            },
        )
    }
}

fn selectable(
    rect: Div,
    selection: &Entity<ProseSelection>,
    link: Option<(usize, &str)>,
    index_at: impl Fn(Point<Pixels>) -> usize + 'static,
) -> AnyElement {
    let down = selection.clone();
    let fragment = rect
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |event, w, cx| {
            down.update(cx, |s, cx| {
                if !s.current(cx) {
                    return;
                }
                s.capture.start();
                s.anchor = index_at(event.position);
                s.caret = s.anchor;
                w.focus(&s.focus);
                cx.notify();
            });
        });
    let Some((start, url)) = link else {
        return fragment.into_any_element();
    };
    let url = url.to_owned();
    let state = selection.clone();
    fragment
        .id(("hover-link", start))
        .cursor_pointer()
        .on_click(move |_, w, cx| {
            let s = state.read(cx);
            if s.current(cx) && s.focus.is_focused(w) && s.range().is_empty() {
                cx.open_url(&url);
            }
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::Viewer;
    use gpui::{
        Context, Entity, IntoElement, MouseButton, Render, Window, div, point, prelude::*, px, size,
    };
    #[test]
    fn documentation_preserves_its_heading_scale_with_a_twenty_pixel_h5() {
        for (level, size, height) in [
            (None, 12., 18.),
            (Some(1), 18., 27.),
            (Some(2), 17., 25.5),
            (Some(3), 16., 24.),
            (Some(4), 15., 22.5),
            (Some(5), 14., 20.),
            (Some(6), 13., 19.5),
        ] {
            let mut element = super::paragraph_style(div(), level);
            let style = element.text_style().as_ref().unwrap();
            assert_eq!(style.font_size, Some(super::dp(size).into()));
            assert_eq!(style.line_height, Some(super::dp(height).into()));
        }
    }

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

    fn open_card(
        cx: &mut gpui::TestAppContext,
    ) -> (
        tempfile::TempDir,
        Entity<Card>,
        &mut gpui::VisualTestContext,
    ) {
        let data = tempfile::tempdir().unwrap();
        crate::store::State::for_repo(data.path())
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
        (data, card, cx)
    }

    #[gpui::test]
    fn hover_animation_preserves_wrapping_and_edge_placement(cx: &mut gpui::TestAppContext) {
        use std::time::Duration;
        let (_data, card, cx) = open_card(cx);
        let text = concat!(
            "```python\n",
            "class BaseHTTPRequestHandler(request, client_address, server, *, directory=None)\n",
            "```\n\n",
            "One line identifying the request type and path with **headers** and `code`."
        );
        let selectors = [
            "Symbol information",
            "Hover signature",
            "Hover documentation",
            "Hover fragment 9",
            "Hover fragment 38",
            "Hover fragment 52",
        ];
        for width in [760., 360., 250.] {
            cx.simulate_resize(size(px(width), px(650.)));
            let anchor = point(px(width - 1.), px(649.));
            cx.update(|w, cx| {
                let v = card.read(cx).0.clone();
                v.update(cx, |v, _| {
                    v.hover.reset();
                    v.hover.anchor = anchor;
                    v.hover.content = crate::hover::blocks(text).into();
                });
                w.refresh();
            });
            cx.run_until_parked();
            let mut last = 0;
            let frames = [0, 75, 149, 150, 200].map(|ms| {
                cx.executor()
                    .advance_clock(Duration::from_millis(ms - last));
                last = ms;
                cx.update(|w, _| w.refresh());
                cx.run_until_parked();
                let bounds = selectors.map(|s| cx.debug_bounds(s).unwrap_or_else(|| panic!("{s}")));
                (ms, bounds)
            });
            let settled = frames[3].1;
            assert_eq!(settled, frames[4].1);
            assert!(settled[1].size.height > px(18.));
            let pivot = settled[0].bottom_right();
            assert!((pivot.x - px(width - 4.)).abs() <= px(1.));
            assert!((pivot.y - px(646.)).abs() <= px(1.));
            for (ms, frame) in frames {
                let scale =
                    0.97 + 0.03 * crate::motion::entrance_progress(Duration::from_millis(ms));
                for ((s, bounds), final_bounds) in selectors.into_iter().zip(frame).zip(settled) {
                    let expected = pivot + (final_bounds.origin - pivot) * scale;
                    let error = bounds.origin - expected;
                    assert!(
                        error.x.abs() <= px(1.1) && error.y.abs() <= px(1.1),
                        "{s} at {ms}ms, {width}px: {bounds:?}, expected {expected:?}"
                    );
                    assert!(
                        (bounds.size.height - final_bounds.size.height * scale).abs() <= px(1.1)
                    );
                    assert!((bounds.size.width - final_bounds.size.width * scale).abs() <= px(1.1));
                }
            }
        }
    }

    #[gpui::test]
    fn dragging_beyond_the_documentation_scrolls_and_copies_prose(cx: &mut gpui::TestAppContext) {
        let (_data, card, cx) = open_card(cx);
        let text = (0..48)
            .map(|i| format!("paragraph{i} λ\n\n"))
            .collect::<String>();
        cx.update(|w, cx| {
            let view = card.read(cx).0.clone();
            view.update(cx, |v, _| {
                v.hover.reset();
                v.hover.anchor = point(px(20.), px(20.));
                v.hover.content = crate::hover::blocks(&text).into();
            });
            w.refresh();
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let viewport = cx.debug_bounds("Hover viewport").unwrap();
        let first = cx.debug_bounds("Hover content").unwrap();
        let origin = first.top();
        let start = first.origin + point(px(13.1), px(22.));
        let end = point(viewport.right(), viewport.bottom() + px(130.));
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        for _ in 0..8 {
            cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
            cx.run_until_parked();
        }
        let scrolled = cx.debug_bounds("Hover content").unwrap().top();
        assert!(
            origin - scrolled > viewport.size.height,
            "{origin:?} -> {scrolled:?} viewport={viewport:?} first={first:?}"
        );
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-c");
        let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert!(
            copied.starts_with("paragraph0 λ") && copied.contains("paragraph14 λ"),
            "{copied}"
        );
        cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("Hover content").unwrap().top(), scrolled);
    }

    #[gpui::test]
    fn styled_text_is_interactive_during_hover_entry(cx: &mut gpui::TestAppContext) {
        let (_data, card, cx) = open_card(cx);
        cx.update(|w, cx| {
            let v = card.read(cx).0.clone();
            v.update(cx, |v, _| {
                v.hover.reset();
                v.hover.anchor = point(px(755.), px(545.));
                v.hover.content =
                    crate::hover::blocks("The reviewed `signal` [docs](https://example.com/api)")
                        .into();
            });
            w.refresh();
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(75));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        let first = cx.debug_bounds("Hover fragment 0").unwrap();
        let code = cx.debug_bounds("Hover fragment 13").unwrap();
        let start = point(first.left() + px(0.2), first.center().y);
        let end = point(code.right() - px(1.), code.center().y);
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some("The reviewed signal")
        );
        let link = cx.debug_bounds("Hover fragment 20").unwrap();
        cx.simulate_click(link.center(), Default::default());
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/api"));
    }

    #[gpui::test]
    fn documentation_fits_content_and_copies_styled_unicode(cx: &mut gpui::TestAppContext) {
        let (_data, card, cx) = open_card(cx);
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
        // Python ty returns a code fence followed by prose, hard breaks and lists.
        let handler = concat!(
            "```xml\n<class 'BaseHTTPRequestHandler'>\n```\n---\n",
            "1. One line identifying the request type and path  \n",
            "   &lt;command&gt; &lt;path&gt; &lt;version&gt;\n",
            "2. An optional set of headers\n\n",
            "- A file containing the incoming request\n",
        );
        for width in [760., 360., 250.] {
            cx.simulate_resize(size(px(width), px(550.)));
            let card = show(cx, handler);
            let word = cx.debug_bounds("Hover fragment 9").unwrap();
            assert!(
                word.size.width > px(30.) && word.size.height == px(18.),
                "{word:?}"
            );
            assert!(word.left() > card.left() && word.right() <= card.right());
        }
        cx.simulate_resize(size(px(760.), px(550.)));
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
