use crate::{git::Line, store::Pos};
use gpui::{Bounds, Pixels, Point, TextLayout, px};
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Signed pixels per drag event, following Zed's editor mouse selection curve.
/// GPUI on macOS repeats held drag events every 16 ms even without movement.
pub(crate) fn drag_scroll(viewport: Bounds<Pixels>, y: Pixels, line_height: Pixels) -> Pixels {
    let margin = line_height.min(viewport.size.height / 3.);
    if margin <= px(0.) {
        return px(0.);
    }
    let top = viewport.top() + margin;
    let bottom = viewport.bottom() - margin;
    let distance = f32::from(y - y.clamp(top, bottom));
    line_height * distance.signum() * (distance.abs().powf(1.2) / 100.).min(3.)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SelectionUnit {
    Character,
    Word,
    Line,
    Revision,
}

impl SelectionUnit {
    pub fn from_clicks(count: usize) -> Self {
        match count {
            0 | 1 => Self::Character,
            2 => Self::Word,
            3 => Self::Line,
            _ => Self::Revision,
        }
    }

    pub fn hit(self, layout: &TextLayout, point: Point<Pixels>, line: &Line) -> Range<usize> {
        let text = line.text.as_str();
        match (self, layout.index_for_position(point)) {
            (Self::Line | Self::Revision, _) => 0..line.selection_end(),
            (Self::Word, Ok(byte)) => word_range(text, byte),
            (Self::Character, Ok(byte)) => {
                let caret = nearest_caret(layout, point.x, text, byte);
                caret..caret
            }
            (_, Err(edge)) => {
                let caret = grapheme_start(text, edge);
                caret..caret
            }
        }
    }
}

pub fn revision_range(lines: &[Line], at: Pos) -> Option<(Pos, Pos)> {
    let mut rows = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| at.side.number(l).is_some());
    let (first, line) = rows.next()?;
    // A snapshot ending in LF also has an empty editor row after the last newline.
    let (last, tail) = rows
        .rfind(|(_, l)| l.selection_end() > 0)
        .unwrap_or((first, line));
    Some((
        Pos {
            line: first,
            byte: 0,
            ..at
        },
        Pos {
            line: last,
            byte: tail.selection_end(),
            ..at
        },
    ))
}

/// Extract just the selected revision, including hidden rows but never diff markers.
pub fn selected_text(lines: &[Line], (a, b): (Pos, Pos)) -> Option<String> {
    if a.file != b.file || a.side != b.side || a == b {
        return None;
    }
    let (start, end) = if (a.line, a.byte) < (b.line, b.byte) {
        (a, b)
    } else {
        (b, a)
    };
    let mut expected = start.side.number(lines.get(start.line)?)?;
    let mut result = String::new();
    for (offset, line) in lines.get(start.line..=end.line)?.iter().enumerate() {
        let Some(number) = start.side.number(line) else {
            continue;
        };
        if number != expected {
            return None;
        }
        expected += 1;
        let from = if offset == 0 { start.byte } else { 0 };
        let last = start.line + offset == end.line;
        let to = if last {
            end.byte.min(line.text.len())
        } else {
            line.text.len()
        };
        result.push_str(line.text.get(from..to)?);
        if !last || (end.byte > to && line.has_newline) {
            result.push('\n');
        }
    }
    Some(result)
}

fn nearest_caret(layout: &TextLayout, x: Pixels, text: &str, hit: usize) -> usize {
    let start = grapheme_start(text, hit);
    let Some(grapheme) = text[start..].graphemes(true).next() else {
        return start;
    };
    let end = start + grapheme.len();
    // The trailing edge belongs to the clicked visual row even at a soft wrap.
    // Use the shaped advance so the final character and multi-scalar graphemes
    // have the same left-half/right-half behavior as the rest of the line.
    let (Some(edge), Some(line)) = (
        layout.position_for_index(end),
        layout.line_layout_for_index(0),
    ) else {
        return start;
    };
    let glyphs = &line.unwrapped_layout;
    let advance = glyphs.x_for_index(end) - glyphs.x_for_index(start);
    if x < edge.x - advance / 2. {
        start
    } else {
        end
    }
}

fn grapheme_start(text: &str, byte: usize) -> usize {
    let byte = text.floor_char_boundary(byte.min(text.len()));
    let mut cursor = GraphemeCursor::new(byte, text.len(), true);
    if cursor.is_boundary(text, 0).expect("complete line") {
        byte
    } else {
        cursor
            .prev_boundary(text, 0)
            .expect("complete line")
            .unwrap_or(0)
    }
}

#[derive(PartialEq, Eq)]
enum WordClass {
    Identifier,
    Space,
    Punctuation,
}

fn word_class(grapheme: &str) -> WordClass {
    let first = grapheme.chars().next().expect("nonempty grapheme");
    if unicode_ident::is_xid_continue(first) {
        WordClass::Identifier
    } else if first.is_whitespace() {
        WordClass::Space
    } else {
        WordClass::Punctuation
    }
}

fn word_range(text: &str, byte: usize) -> Range<usize> {
    let byte = grapheme_start(text, byte);
    let Some(first) = text[byte..].graphemes(true).next() else {
        return byte..byte;
    };
    run_at_boundary(text, byte, word_class(first))
}

fn run_at_boundary(text: &str, byte: usize, class: WordClass) -> Range<usize> {
    let same_class = |g: &&str| word_class(g) == class;
    let left: usize = text[..byte]
        .graphemes(true)
        .rev()
        .take_while(same_class)
        .map(str::len)
        .sum();
    let right: usize = text[byte..]
        .graphemes(true)
        .take_while(same_class)
        .map(str::len)
        .sum();
    byte - left..byte + right
}

#[derive(Clone, Copy)]
pub struct SelectionDrag {
    pub unit: SelectionUnit,
    pub start: Pos,
    pub end_byte: usize,
}

impl SelectionDrag {
    pub fn selection_to(self, hit: Pos, end_byte: usize) -> (Pos, Pos) {
        let start = Pos {
            side: hit.side,
            ..self.start
        };
        if (hit.line, hit.byte) < (start.line, start.byte) {
            (
                Pos {
                    byte: self.end_byte,
                    ..start
                },
                hit,
            )
        } else {
            (
                start,
                Pos {
                    byte: end_byte.max(if hit.line == start.line {
                        self.end_byte
                    } else {
                        0
                    }),
                    ..hit
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_scroll_has_a_quiet_center_and_symmetric_acceleration() {
        let bounds = Bounds::new(
            gpui::point(px(10.), px(50.)),
            gpui::size(px(100.), px(120.)),
        );
        let delta = |y| drag_scroll(bounds, px(y), px(20.));
        assert_eq!(delta(70.), px(0.));
        assert_eq!(delta(150.), px(0.));
        assert_eq!(delta(120.), px(0.));
        assert!(delta(155.) > px(0.));
        assert!((delta(160.) - px(3.1697865)).abs() < px(0.0001));
        assert_eq!(drag_scroll(bounds, px(1000.), px(0.)), px(0.));
        assert_eq!(drag_scroll(Bounds::default(), px(-100.), px(20.)), px(0.));
        assert!(delta(160.) > delta(155.) * 2.);
        assert!(delta(180.) > delta(170.));
        assert_eq!(delta(160.), -delta(60.));
        assert_eq!(delta(800.), px(60.));
        assert_eq!(delta(-400.), px(-60.));
        let tiny = Bounds::new(bounds.origin, gpui::size(px(100.), px(12.)));
        assert_eq!(drag_scroll(tiny, px(54.), px(20.)), px(0.));
        assert_eq!(drag_scroll(tiny, px(58.), px(20.)), px(0.));
        assert!(drag_scroll(tiny, px(53.), px(20.)) < px(0.));
        assert!(drag_scroll(tiny, px(59.), px(20.)) > px(0.));
    }

    #[test]
    fn words_follow_identifier_space_and_punctuation_runs() {
        let text = "  camelCase::snake_case2 + κόσμος_cafe\u{301}  👩‍💻";
        for word in [
            "  ",
            "camelCase",
            "::",
            "snake_case2",
            "+",
            "κόσμος_cafe\u{301}",
            "👩‍💻",
        ] {
            let start = text.find(word).unwrap();
            for (i, _) in word.char_indices() {
                assert_eq!(&text[word_range(text, start + i)], word);
            }
        }
        assert_eq!(word_range(text, text.len()), text.len()..text.len());
        assert_eq!(word_range("", 0), 0..0);
    }
}
