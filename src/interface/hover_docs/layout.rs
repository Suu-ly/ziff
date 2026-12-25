//! Lay out the Markdown tree at the resting size. Only the resolved rectangles and
//! shaped lines survive the frame. The animated card never asks flexbox to wrap text.
use super::*;
use std::{cell::RefCell, sync::Arc};

pub(super) enum Decoration {
    Documentation,
    Signature,
    Quote,
    Row,
    Rule,
    Fragment {
        start: usize,
        code: bool,
        left: bool,
        right: bool,
        link: Option<String>,
        line: usize,
    },
}

#[derive(Default)]
pub(super) struct Document {
    pub text: String,
    boxes: Vec<(Rc<Cell<Option<LayoutId>>>, Decoration)>,
    lines: Vec<Rc<RefCell<MeasuredLine>>>,
}

pub(in crate::interface) struct Layout {
    pub size: Size<Pixels>,
    pub text: String,
    pub(super) boxes: Vec<(Bounds<Pixels>, Decoration)>,
    pub(super) lines: Vec<Line>,
}

pub(super) struct Line {
    bounds: Bounds<Pixels>,
    height: Pixels,
    shaped: WrappedLine,
    prose: Option<(usize, TextRun)>,
}

#[derive(Default)]
struct MeasuredLine {
    id: Option<LayoutId>,
    height: Pixels,
    shaped: WrappedLine,
    prose: Option<(usize, TextRun)>,
}

enum Measure {
    Box(AnyElement, Rc<Cell<Option<LayoutId>>>),
    Text {
        text: SharedString,
        tokens: Vec<(Range<usize>, HighlightStyle)>,
        offset: Option<usize>,
        output: Rc<RefCell<MeasuredLine>>,
    },
}

impl Document {
    pub fn record(&mut self, element: impl IntoElement, decoration: Decoration) -> AnyElement {
        let id = Rc::default();
        self.boxes.push((Rc::clone(&id), decoration));
        Measure::Box(element.into_any_element(), id).into_any_element()
    }

    pub fn label(&mut self, text: impl Into<SharedString>) -> AnyElement {
        self.line(text.into(), None, Vec::new())
    }

    pub fn signature(&mut self, line: &crate::git::Line, p: Palette) -> AnyElement {
        let tokens = line
            .tokens
            .iter()
            .map(|(r, t)| (r.clone(), p.token_style(*t)))
            .collect();
        self.line(line.text.clone().into(), None, tokens)
    }

    pub fn fragment(&mut self, text: &str, offset: usize) -> (usize, AnyElement) {
        let index = self.lines.len();
        (
            index,
            self.line(text.to_owned().into(), Some(offset), Vec::new()),
        )
    }

    fn line(
        &mut self,
        text: SharedString,
        offset: Option<usize>,
        tokens: Vec<(Range<usize>, HighlightStyle)>,
    ) -> AnyElement {
        let output = Rc::default();
        self.lines.push(Rc::clone(&output));
        Measure::Text {
            text,
            tokens,
            offset,
            output,
        }
        .into_any_element()
    }

    pub fn finish(self, tree: Div, max_width: Pixels, w: &mut Window, cx: &mut App) -> Layout {
        let mut tree = tree.into_any_element();
        let max = AvailableSpace::MaxContent;
        let width = tree
            .layout_as_root(size(max, max), w, cx)
            .width
            .ceil()
            .min(max_width);
        let extent = tree.layout_as_root(size(AvailableSpace::Definite(width), max), w, cx);
        let mut bounds = |id: LayoutId| {
            let mut b = w.layout_bounds(id);
            b.origin -= w.element_offset();
            b
        };
        let boxes = self
            .boxes
            .into_iter()
            .map(|(id, decoration)| (bounds(id.get().unwrap()), decoration))
            .collect();
        let lines = self
            .lines
            .into_iter()
            .map(|output| {
                let line = output.take();
                Line {
                    bounds: bounds(line.id.unwrap()),
                    height: line.height,
                    shaped: line.shaped,
                    prose: line.prose,
                }
            })
            .collect();
        Layout {
            size: extent,
            text: self.text,
            boxes,
            lines,
        }
    }
}

impl IntoElement for Measure {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Measure {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        match self {
            Self::Box(element, slot) => {
                let id = element.request_layout(w, cx);
                slot.set(Some(id));
                (id, ())
            }
            Self::Text {
                text,
                tokens,
                offset,
                output,
            } => {
                let style = w.text_style();
                let font_size = style.font_size.to_pixels(w.rem_size());
                let height = style.line_height.to_pixels(font_size.into(), w.rem_size());
                let runs = text_runs(&style, text.len(), tokens);
                let prose = offset.map(|start| (start, style.to_run(text.len())));
                let text = text.clone();
                let target = output.clone();
                let id =
                    w.request_measured_layout(Style::default(), move |known, available, w, _| {
                        let width = match (style.white_space, available.width) {
                            (WhiteSpace::Normal, AvailableSpace::Definite(x)) => {
                                known.width.or(Some(x))
                            }
                            (WhiteSpace::Normal, _) => known.width,
                            _ => None,
                        };
                        // The Markdown builder already separates hard breaks and signature lines.
                        let line = w
                            .text_system()
                            .shape_text(text.clone(), font_size, &runs, width, None)
                            .ok()
                            .and_then(|mut lines| lines.pop())
                            .unwrap_or_default();
                        let mut extent = line.size(height);
                        extent.width = extent.width.ceil();
                        target.borrow_mut().shaped = line;
                        extent
                    });
                let mut out = output.borrow_mut();
                out.id = Some(id);
                out.height = height;
                out.prose = prose;
                (id, ())
            }
        }
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
        unreachable!("measurement tree is never prepainted")
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
        unreachable!("measurement tree is never painted")
    }
}

fn text_runs(
    style: &TextStyle,
    len: usize,
    tokens: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    for (range, highlight) in tokens {
        if start < range.start {
            runs.push(style.to_run(range.start - start));
        }
        runs.push(style.clone().highlight(*highlight).to_run(range.len()));
        start = range.end;
    }
    if start < len {
        runs.push(style.to_run(len - start));
    }
    runs
}

impl Line {
    pub fn index_at(&self, position: Point<Pixels>) -> usize {
        let (start, _) = self.prose.as_ref().unwrap();
        let at = position - self.bounds.origin;
        if at.y < px(0.) {
            *start
        } else if at.y > self.bounds.size.height {
            *start + self.shaped.len()
        } else {
            *start
                + self
                    .shaped
                    .index_for_position(at, self.height)
                    .unwrap_or_else(|edge| edge)
        }
    }

    // Selection changes decoration runs only. Retain the original glyphs even when
    // the selection cuts across a ligature or a soft wrap.
    fn selected(&self, range: &Range<usize>, p: Palette, w: &Window) -> Option<WrappedLine> {
        let (start, run) = self.prose.as_ref()?;
        let from = range.start.saturating_sub(*start);
        let to = range.end.saturating_sub(*start).min(run.len);
        if from >= to {
            return None;
        }
        let runs = [
            TextRun {
                len: from,
                ..run.clone()
            },
            TextRun {
                len: to - from,
                color: rgb(p.on_accent).into(),
                background_color: Some(rgb(p.accent_fill).into()),
                ..run.clone()
            },
            TextRun {
                len: run.len - to,
                ..run.clone()
            },
        ];
        let mut line = w
            .text_system()
            .shape_text(
                self.shaped.text.clone(),
                self.shaped.font_size(),
                &runs,
                self.shaped.wrap_width,
                None,
            )
            .ok()?
            .pop()?;
        *line = Arc::clone(&self.shaped);
        Some(line)
    }
}

impl Layout {
    // Ignore decorative labels and code signatures. In a gap, prefer the nearest
    // row, then the closest fragment on that row.
    pub(super) fn nearest_prose(&self, at: Point<Pixels>) -> Option<(usize, Pixels)> {
        let line = self
            .lines
            .iter()
            .filter(|l| l.prose.is_some())
            .min_by_key(|l| {
                let b = l.bounds;
                (
                    (at.y - at.y.clamp(b.top(), b.bottom())).abs(),
                    (at.x - at.x.clamp(b.left(), b.right())).abs(),
                )
            })?;
        Some((line.index_at(at), line.height))
    }

    pub fn paint(
        &self,
        origin: Point<Pixels>,
        scale: f32,
        selection: Range<usize>,
        p: Palette,
        w: &mut Window,
        cx: &mut App,
    ) {
        let clip = w.content_mask().bounds;
        for line in &self.lines {
            let at = origin + line.bounds.origin * scale;
            if !clip.intersects(&Bounds::new(at, line.bounds.size.map(|v| v * scale))) {
                continue;
            }
            let selected = line.selected(&selection, p, w);
            let shaped = selected.as_ref().unwrap_or(&line.shaped);
            let scaled = (scale != 1.).then(|| scaled_line(shaped, scale));
            let painted = scaled.as_ref().unwrap_or(shaped);
            let height = line.height * scale;
            if selected.is_some() {
                let _ = painted.paint_background(at, height, TextAlign::Left, None, w, cx);
            }
            let _ = painted.paint(at, height, TextAlign::Left, None, w, cx);
        }
    }
}

use crate::interface::popup_ui::scaled_line;

#[cfg(test)]
mod tests {
    use super::{px, scaled_line};
    #[gpui::test]
    fn scaled_glyphs_keep_the_original_wraps_and_byte_offsets(cx: &mut gpui::TestAppContext) {
        use std::time::Duration;
        let cx = cx.add_empty_window();
        let line = cx.update(|w, _| {
            let signature =
                "BaseHTTPRequestHandler(request, client_address, server, *, directory=None)";
            let run = w.text_style().to_run(signature.len());
            w.text_system()
                .shape_text(signature.into(), px(12.), &[run], Some(px(153.)), None)
                .unwrap()
                .pop()
                .unwrap()
        });
        assert!(!line.wrap_boundaries.is_empty());
        for ms in [0, 75, 149, 150, 200] {
            let scale = 0.97 + 0.03 * crate::motion::entrance_progress(Duration::from_millis(ms));
            let frame = scaled_line(&line, scale);
            assert_eq!(frame.wrap_boundaries, line.wrap_boundaries);
            assert_eq!(frame.runs().len(), line.runs().len());
            for (animated, original) in frame.runs().iter().zip(line.runs()) {
                assert_eq!(animated.font_id, original.font_id);
                assert_eq!(animated.glyphs.len(), original.glyphs.len());
                for (glyph, source) in animated.glyphs.iter().zip(&original.glyphs) {
                    assert_eq!((glyph.id, glyph.index), (source.id, source.index));
                    assert_eq!(glyph.position, source.position * scale);
                }
            }
        }
    }
}
