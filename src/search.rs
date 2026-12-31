use crate::{
    git::{File, Line},
    store::Side,
};
use regex::{Regex, RegexBuilder};
use std::sync::Arc;

pub const LIMIT: usize = 10_000;
use std::{
    collections::HashMap,
    ops::{Deref, Range},
};

#[derive(Default, Clone, Copy)]
pub struct Options {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Copy)]
pub enum Flag {
    Case,
    Word,
    Regex,
}

impl Options {
    pub fn enabled(self, flag: Flag) -> bool {
        match flag {
            Flag::Case => self.case_sensitive,
            Flag::Word => self.whole_word,
            Flag::Regex => self.regex,
        }
    }
    pub fn toggle(&mut self, flag: Flag) {
        let enabled = match flag {
            Flag::Case => &mut self.case_sensitive,
            Flag::Word => &mut self.whole_word,
            Flag::Regex => &mut self.regex,
        };
        *enabled = !*enabled;
    }
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub file: usize,
    pub side: Side,
    pub first: usize,
    pub last: usize,
    pub start: usize,
    pub end: usize,
    pub shared: bool,
}
impl Hit {
    pub fn bytes(&self, index: usize, line: &Line, side: Option<Side>) -> Option<Range<usize>> {
        if !(self.first..=self.last).contains(&index)
            || (!self.shared && side.is_some_and(|s| s != self.side))
            || self.side.number(line).is_none()
        {
            return None;
        }
        Some(
            (if index == self.first { self.start } else { 0 })..(if index == self.last {
                self.end
            } else {
                line.text.len()
            }),
        )
    }
    fn key(&self) -> (usize, usize, usize, usize) {
        (self.first, self.start, self.last, self.end)
    }
}

#[derive(Default)]
pub struct Results {
    pub truncated: bool,
    hits: Vec<Hit>,
    by_line: HashMap<(usize, usize), Vec<usize>>,
}
impl Deref for Results {
    type Target = [Hit];
    fn deref(&self) -> &[Hit] {
        &self.hits
    }
}
impl Results {
    pub fn continuation(&self, previous: &Hit) -> Option<usize> {
        let start = (previous.first, previous.start);
        let end = (previous.last, previous.end);
        self.on_line(previous.file, previous.first)
            .filter(|(_, hit)| hit.shared || previous.shared || hit.side == previous.side)
            .filter(|(_, hit)| {
                let next = (hit.first, hit.start);
                start == next || (next < end && start < (hit.last, hit.end))
            })
            .min_by_key(|(_, hit)| (hit.first, hit.start) != start)
            .map(|(index, _)| index)
    }

    pub fn on_line(&self, file: usize, line: usize) -> impl Iterator<Item = (usize, &Hit)> {
        self.by_line
            .get(&(file, line))
            .into_iter()
            .flatten()
            .map(|&i| (i, &self.hits[i]))
    }
}

// Each block is contiguous text from one revision, independent of display folds.
pub(crate) struct Block {
    pub text: Arc<str>,
    pub rows: Vec<(usize, usize)>, // (byte offset, original patch index)
}
impl Block {
    pub fn source(text: &str) -> Self {
        // Equivalent to splitting on LF and stripping one trailing CR from each line.
        let text = text.strip_suffix('\r').unwrap_or(text);
        let text: Arc<str> = if text.contains("\r\n") {
            text.replace("\r\n", "\n").into()
        } else {
            text.into()
        };
        let rows = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .enumerate()
            .map(|(i, byte)| (byte, i))
            .collect();
        Self { text, rows }
    }

    pub fn range(&self, i: usize) -> Range<usize> {
        let start = self.rows[i].0;
        let end = self.rows.get(i + 1).map_or(self.text.len(), |r| r.0);
        let newline = end > start && self.text.as_bytes()[end - 1] == b'\n';
        start..end - usize::from(newline)
    }
    pub fn lines(&self) -> impl Iterator<Item = &str> + Clone {
        (0..self.rows.len()).map(|i| &self.text[self.range(i)])
    }
}

fn blocks(file: &File, side: Side) -> Vec<Block> {
    let mut result = Vec::new();
    let mut previous = None;
    let mut text = String::new();
    let mut rows = Vec::new();
    for (id, line) in file.lines.iter().enumerate() {
        let Some(number) = side.number(line) else {
            continue;
        };
        if !rows.is_empty() && previous != number.checked_sub(1) {
            result.push(Block {
                text: std::mem::take(&mut text).into(),
                rows: std::mem::take(&mut rows),
            });
        }
        if !rows.is_empty() {
            text.push('\n');
        }
        rows.push((text.len(), id));
        text.push_str(&line.text);
        previous = Some(number);
    }
    if let Some(&(_, last)) = rows.last() {
        // Keep the final line break searchable without adding a synthetic diff row.
        if file.lines[last].has_newline {
            text.push('\n');
        }
        result.push(Block {
            text: text.into(),
            rows,
        });
    }
    result
}

struct Candidate<'a> {
    hit: Hit,
    rows: &'a [(usize, usize)],
}

fn candidates<'a>(
    file: usize,
    side: Side,
    blocks: &'a [Block],
    pattern: &'a Regex,
) -> impl Iterator<Item = Candidate<'a>> {
    blocks.iter().flat_map(move |block| {
        let row_at = |i| block.rows.partition_point(|&(offset, _)| offset <= i) - 1;
        pattern.find_iter(&block.text).map(move |m| {
            let start = row_at(m.start());
            let end = row_at(m.end());
            let (from, first) = block.rows[start];
            let (to, last) = block.rows[end];
            Candidate {
                hit: Hit {
                    file,
                    side,
                    first,
                    last,
                    start: (m.start() - from).min(block.range(start).len()),
                    end: (m.end() - to).min(block.range(end).len()),
                    shared: false,
                },
                rows: &block.rows[start..=end],
            }
        })
    })
}

#[derive(Default)]
pub struct Index(pub(crate) Vec<[Vec<Block>; 2]>);
impl Index {
    pub fn prepare(files: &mut [File], current: impl Fn() -> bool) -> Option<Self> {
        let mut index = Vec::with_capacity(files.len());
        for file in files {
            if !current() {
                return None;
            }
            let sides = [Side::Base, Side::Source].map(|side| blocks(file, side));
            for block in sides.iter().flatten() {
                for (i, &(_, line)) in block.rows.iter().enumerate() {
                    file.lines[line].text =
                        crate::git::LineText::slice(block.text.clone(), block.range(i));
                }
            }
            index.push(sides);
        }
        Some(Self(index))
    }
    #[cfg(test)]
    pub fn new(files: &[File]) -> Self {
        Self(
            files
                .iter()
                .map(|file| [Side::Base, Side::Source].map(|side| blocks(file, side)))
                .collect(),
        )
    }

    #[cfg(test)]
    fn search(
        &self,
        shown: &[usize],
        query: &str,
        options: Options,
    ) -> Result<Results, regex::Error> {
        self.search_while(shown, query, options, || true)
    }

    pub fn search_while(
        &self,
        shown: &[usize],
        query: &str,
        options: Options,
        current: impl Fn() -> bool,
    ) -> Result<Results, regex::Error> {
        let mut result = Results::default();
        if query.is_empty() {
            return Ok(result);
        }
        let expression = if options.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        let expression = if options.whole_word {
            format!(r"\b(?:{expression})\b")
        } else {
            expression
        };
        let pattern = RegexBuilder::new(&expression)
            .case_insensitive(!options.case_sensitive)
            .multi_line(true)
            .build()?;
        for &file in shown {
            if !current() {
                return Ok(Results::default());
            }
            let [base, source] = &self.0[file];
            let mut left = candidates(file, Side::Base, base, &pattern).peekable();
            let mut right = candidates(file, Side::Source, source, &pattern).peekable();
            // Both iterators are in original patch order. Never materialize a whole
            // file of matches, even when one line alone exceeds the result budget.
            loop {
                if result.hits.len() % 256 == 0 && !current() {
                    return Ok(Results::default());
                }
                let take_left = match (left.peek(), right.peek()) {
                    (None, None) => break,
                    (Some(a), Some(b)) => a.hit.key() <= b.hit.key(),
                    (a, _) => a.is_some(),
                };
                if result.hits.len() == LIMIT {
                    result.truncated = true;
                    return Ok(result);
                }
                let Candidate { mut hit, rows } = if take_left {
                    left.next().unwrap()
                } else {
                    right.next().unwrap()
                };
                if take_left
                    && right
                        .next_if(|other| {
                            other.hit.key() == hit.key()
                                && rows.iter().map(|r| r.1).eq(other.rows.iter().map(|r| r.1))
                        })
                        .is_some()
                {
                    hit.shared = true;
                }
                for &(_, row) in rows {
                    result
                        .by_line
                        .entry((file, row))
                        .or_default()
                        .push(result.hits.len());
                }
                result.hits.push(hit);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Kind;

    fn matches(files: &[File], shown: &[usize], query: &str) -> Results {
        Index::new(files)
            .search(shown, query, Options::default())
            .unwrap()
    }

    #[test]
    fn distinct_limit_is_exact_and_cancellable_within_one_line() {
        let options = Options {
            regex: true,
            ..Default::default()
        };
        for count in [LIMIT, LIMIT + 1, 1_000_000] {
            let block = || Block {
                text: "x".repeat(count).into(),
                rows: vec![(0, 0)],
            };
            let index = Index(vec![[vec![block()], vec![block()]]]);
            let hits = index.search(&[0], ".", options).unwrap();
            assert_eq!(hits.len(), LIMIT);
            assert!(hits.iter().all(|hit| hit.shared));
            assert_eq!(hits.truncated, count > LIMIT);
            assert_eq!(hits[LIMIT - 1].end, LIMIT);
            let calls = std::cell::Cell::new(0);
            let cancelled = index
                .search_while(&[0], ".", options, || {
                    calls.set(calls.get() + 1);
                    calls.get() < 4
                })
                .unwrap();
            assert!(cancelled.is_empty());
            assert_eq!(calls.get(), 4);
        }
    }

    #[test]
    fn blocks_follow_one_revision_and_include_unchanged_lines() {
        let lines = [
            (Kind::Context, Some(1), Some(1), "first"),
            (Kind::Context, Some(2), Some(2), "  exact"),
            (Kind::Delete, Some(3), None, "  before"),
            (Kind::Add, None, Some(3), "  after"),
            (Kind::Context, Some(4), Some(4), "tail"),
            (Kind::Add, None, Some(9), "detached"),
        ]
        .into_iter()
        .map(|(kind, old, new, text)| Line {
            kind,
            old,
            new,
            text: text.into(),
            has_newline: false,
            tokens: vec![],
            base_tokens: None,
        })
        .collect();
        let files = [File {
            versions: String::new(),
            path: "a.ts".into(),
            before: "a.ts".into(),
            status: 'M',
            added: 2,
            removed: 1,
            binary: false,
            max_line_number: 9,
            lines,
            gaps: vec![],
            compact: None,
            paired: vec![],
        }];
        for query in ["before\n  after", "tail\ndetached", "exact\nafter"] {
            assert!(matches(&files, &[0], query).is_empty(), "{query}");
        }
        assert!(matches(&files, &[], "exact\n  after").is_empty());
        let index = Index::new(&files);
        let shared = matches(&files, &[0], "first\n  exact");
        assert_eq!(shared.len(), 1);
        assert!(shared[0].shared);
        assert_eq!(matches(&files, &[0], "TAIL")[0].first, 4);
        let case = Options {
            case_sensitive: true,
            ..Default::default()
        };
        assert!(index.search(&[0], "TAIL", case).unwrap().is_empty());
        let word = Options {
            whole_word: true,
            ..Default::default()
        };
        assert!(index.search(&[0], "act", word).unwrap().is_empty());
        assert_eq!(index.search(&[0], "exact", word).unwrap().len(), 1);
        let regex = Options {
            regex: true,
            ..Default::default()
        };
        assert!(index.search(&[0], "[", regex).is_err());
        assert_eq!(
            index.search(&[0], r"befo.e\s+tail", regex).unwrap().len(),
            1
        );
        for (middle, side, query) in [
            (2, Side::Base, "XACT\n  BEFORE\nt"),
            (3, Side::Source, "XACT\n  AFTER\nt"),
        ] {
            let hits = matches(&files, &[0], query);
            let [hit] = &hits[..] else {
                panic!("expected one block")
            };
            assert_eq!((hit.side, hit.first, hit.last), (side, 1, 4));
            let range = |i: usize| hit.bytes(i, &files[0].lines[i], Some(side));
            assert_eq!(range(1), Some(3..7));
            assert_eq!(range(middle), Some(0..files[0].lines[middle].text.len()));
            assert_eq!(range(5 - middle), None);
            assert_eq!(range(4), Some(0..1));
        }
    }
}
