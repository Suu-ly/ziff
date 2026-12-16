//! Relocate a reading position in the existing per-side search index.
use crate::{git::File, search::Block, store::Side};
use std::cmp::Reverse;

// Bound the memory retained by tabs which may not be loaded again for a long time.
// Byte slices need not end on a character boundary. They are only used for comparison.
struct Sample {
    len: usize,
    edges: Vec<u8>,
}

impl Sample {
    fn new(text: &str) -> Self {
        let (first, last) = Self::edges(text);
        Self {
            len: text.len(),
            edges: [first, last].concat(),
        }
    }

    fn edges(text: &str) -> (&[u8], &[u8]) {
        let bytes = text.as_bytes();
        let split = bytes.len().min(128);
        (
            &bytes[..split],
            &bytes[split.max(bytes.len().saturating_sub(128))..],
        )
    }

    fn matches(&self, text: &str) -> bool {
        if self.len != text.len() {
            return false;
        }
        let (first, last) = Self::edges(text);
        self.edges.starts_with(first) && self.edges.ends_with(last)
    }
}

pub(crate) struct TextAnchor {
    side: Side,
    number: usize,
    line: Sample,
    before: Option<Sample>,
    after: Option<Sample>,
}

fn text(block: &Block, i: usize) -> &str {
    &block.text[block.range(i)]
}

impl TextAnchor {
    pub fn capture(file: &File, index: &[Vec<Block>; 2], id: usize) -> Option<Self> {
        let line = file.lines.get(id)?;
        let side = if line.new.is_some() {
            Side::Source
        } else {
            Side::Base
        };
        let number = side.number(line)?;
        let blocks = &index[side as usize];
        let block =
            blocks.get(blocks.partition_point(|b| b.rows.last().is_some_and(|r| r.1 < id)))?;
        let i = block.rows.binary_search_by_key(&id, |row| row.1).ok()?;
        Some(Self {
            side,
            number,
            line: Sample::new(&line.text),
            before: i.checked_sub(1).map(|j| Sample::new(text(block, j))),
            after: (i + 1 < block.rows.len()).then(|| Sample::new(text(block, i + 1))),
        })
    }

    // The line number indexes a contiguous revision block, not the mixed diff rows.
    pub fn locate(
        &self,
        file: &File,
        index: &[Vec<Block>; 2],
        current: impl Fn() -> bool,
    ) -> Option<usize> {
        let blocks = &index[self.side as usize];
        let start = |b: &Block| self.side.number(&file.lines[b.rows[0].1]).unwrap();
        let block = blocks.get(
            blocks
                .partition_point(|b| start(b) <= self.number)
                .saturating_sub(1),
        )?;
        let center = self
            .number
            .saturating_sub(start(block))
            .min(block.rows.len() - 1);
        let nearby = center.saturating_sub(64)..(center + 65).min(block.rows.len());
        let mut best = (0, Reverse(usize::MAX), block.rows[center].1);
        let mut consider = |b: &Block, i: usize, distance: usize| {
            let same = self.line.matches(text(b, i));
            let previous = self
                .before
                .as_ref()
                .is_some_and(|s| i > 0 && s.matches(text(b, i - 1)));
            let next = self
                .after
                .as_ref()
                .is_some_and(|s| i + 1 < b.rows.len() && s.matches(text(b, i + 1)));
            let score = 3 * u8::from(same) + u8::from(previous) + u8::from(next);
            best = best.max((score, Reverse(distance), b.rows[i].1));
            same && (previous || self.before.is_none()) && (next || self.after.is_none())
        };
        if consider(block, center, 0) {
            return Some(block.rows[center].1);
        }
        for delta in 1..=64 {
            for i in [center.wrapping_sub(delta), center + delta] {
                if nearby.contains(&i) && consider(block, i, delta) {
                    return Some(block.rows[i].1);
                }
            }
        }
        for b in blocks {
            let first = start(b);
            for i in 0..b.rows.len() {
                if i % 512 == 0 && !current() {
                    return None;
                }
                if !std::ptr::eq(b, block) || !nearby.contains(&i) {
                    consider(b, i, (first + i).abs_diff(self.number));
                }
            }
        }
        Some(best.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Kind, Line};
    use crate::search::Index;

    fn source(body: &str) -> (File, Index) {
        let file = File {
            lines: body
                .lines()
                .enumerate()
                .map(|(i, s)| Line {
                    kind: Kind::Add,
                    old: None,
                    new: Some(i + 1),
                    text: s.into(),
                    has_newline: true,
                    tokens: Vec::new(),
                    base_tokens: None,
                })
                .collect(),
            ..Default::default()
        };
        let index = Index::new(std::slice::from_ref(&file));
        (file, index)
    }

    #[test]
    fn anchor_prefers_surrounding_lines_and_handles_deletion_and_cancellation() {
        let (file, index) = source("before\n同じ\nafter\n");
        let anchor = TextAnchor::capture(&file, &index.0[0], 1).unwrap();
        let prefix = "other\n同じ\nother\n".repeat(40);
        let (moved, index) = source(&format!("{prefix}before\n同じ\nafter\n"));
        assert_eq!(anchor.locate(&moved, &index.0[0], || true), Some(121));
        assert_eq!(anchor.locate(&moved, &index.0[0], || false), None);
        for next in ["before\nreplacement\nafter", "before\nafter"] {
            let (changed, index) = source(next);
            assert_eq!(anchor.locate(&changed, &index.0[0], || true), Some(1));
        }
    }
}
