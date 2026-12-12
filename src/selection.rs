use crate::store::Pos;
use gpui::{Pixels, Point, TextLayout};
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Clone, Copy)]
pub enum SelectionUnit {
    Character,
    Word,
}

impl SelectionUnit {
    pub fn hit(self, layout: &TextLayout, point: Point<Pixels>, text: &str) -> Range<usize> {
        let hit = layout.index_for_position(point);
        match (self, hit) {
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

pub(crate) fn word_at_caret(text: &str, byte: usize) -> Option<&str> {
    let range = run_at_boundary(text, grapheme_start(text, byte), WordClass::Identifier);
    (!range.is_empty()).then(|| &text[range])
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
    fn find_uses_the_word_touching_either_side_of_the_caret() {
        let text = "  κόσμος_cafe\u{301}::other";
        let end = text.find(':').unwrap();
        for byte in [2, 4, end] {
            assert_eq!(word_at_caret(text, byte), Some(&text[2..end]));
        }
        assert_eq!(word_at_caret(text, 1), None);
        assert_eq!(word_at_caret(text, end + 1), None);
        assert_eq!(word_at_caret(text, end + 2), Some("other"));
        assert_eq!(word_at_caret(text, text.len()), Some("other"));
        assert_eq!(word_at_caret("", 0), None);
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
