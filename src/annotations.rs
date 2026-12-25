use crate::{
    git::Review,
    store::{Note, Side},
    viewer::Row,
};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    File(usize),
    Lines(usize, usize, usize),
}

impl Anchor {
    pub fn file(self) -> usize {
        match self {
            Self::File(file) | Self::Lines(file, ..) => file,
        }
    }

    fn placement(self) -> (usize, Option<usize>) {
        match self {
            Self::File(file) => (file, None),
            Self::Lines(file, _, last) => (file, Some(last)),
        }
    }
}

struct NoteHighlight {
    side: Side,
    bytes: Range<usize>,
}

#[derive(Default)]
pub struct NoteIndex {
    highlights: HashMap<(usize, usize), Vec<NoteHighlight>>,
    after: HashMap<(usize, Option<usize>), Vec<usize>>,
}

impl NoteIndex {
    pub fn build(review: &Review, notes: &[Note], anchors: &[Option<Anchor>]) -> Self {
        let mut index = Self::default();
        for (i, (note, anchor)) in notes.iter().zip(anchors).enumerate() {
            let Some(anchor) = *anchor else {
                continue;
            };
            if note.resolved {
                continue;
            }
            index.after.entry(anchor.placement()).or_default().push(i);
            let Anchor::Lines(file, first, last) = anchor else {
                continue;
            };
            let lines = &review.files[file].lines;
            for (offset, line) in lines[first..=last].iter().enumerate() {
                let ix = first + offset;
                if let Some(range) = note_bytes(note, first..=last, ix, line) {
                    index
                        .highlights
                        .entry((file, ix))
                        .or_default()
                        .push(NoteHighlight {
                            side: note.side,
                            bytes: range,
                        });
                }
            }
        }
        index
    }
    pub fn ranges(&self, file: usize, line: usize, side: Option<Side>) -> Vec<Range<usize>> {
        self.highlights
            .get(&(file, line))
            .into_iter()
            .flatten()
            .filter(|mark| side.is_none_or(|side| side == mark.side))
            .map(|mark| mark.bytes.clone())
            .collect()
    }
    pub fn add_rows(&self, rows: &mut Vec<Row>, draft: Option<(Anchor, Option<usize>)>) {
        if self.after.is_empty() && draft.is_none() {
            return;
        }
        let code = std::mem::take(rows);
        rows.reserve(code.len() + self.after.len());
        let mut code = code.into_iter().peekable();
        while let Some(row) = code.next() {
            rows.push(row);
            let file = row.file();
            let mut append = |line| {
                let key = (file, line);
                if let Some(notes) = self.after.get(&key) {
                    for &i in notes {
                        if draft.is_none_or(|(_, edited)| edited != Some(i)) {
                            rows.push(Row::Note(file, i));
                        }
                    }
                }
                if draft.is_some_and(|(anchor, _)| anchor.placement() == key) {
                    rows.push(Row::Draft(file));
                }
            };
            match row {
                // A collapsed file has only a header.
                Row::Header(_) if code.peek().is_some_and(|next| next.file() == file) => {
                    append(None)
                }
                Row::Code(_, a, b) => {
                    for line in a.into_iter().chain(b.filter(|b| Some(*b) != a)) {
                        append(Some(line));
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn note_bytes(
    note: &Note,
    anchor: std::ops::RangeInclusive<usize>,
    ix: usize,
    line: &crate::git::Line,
) -> Option<Range<usize>> {
    if !anchor.contains(&ix) || note.side.number(line).is_none() {
        return None;
    }
    let start = if ix == *anchor.start() {
        note.start_col
    } else {
        0
    };
    let end = if ix == *anchor.end() {
        note.end_col
    } else {
        line.text.len()
    };
    line.text.get(start..end).map(|_| start..end)
}
