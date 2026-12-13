use crate::{
    git::{File, Line},
    store::Side,
};
use regex::RegexBuilder;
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
#[derive(Default)]
struct Block {
    text: String,
    rows: Vec<(usize, usize)>, // (byte offset, original patch index)
}
fn blocks(file: &File, side: Side) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut previous = None;
    for (id, line) in file.lines.iter().enumerate() {
        let Some(number) = side.number(line) else {
            continue;
        };
        if previous != number.checked_sub(1) || blocks.is_empty() {
            blocks.push(Block::default());
        }
        let block = blocks.last_mut().unwrap();
        if !block.rows.is_empty() {
            block.text.push('\n');
        }
        block.rows.push((block.text.len(), id));
        block.text.push_str(&line.text);
        previous = Some(number);
    }
    blocks
}
#[derive(Default)]
pub struct Index(Vec<[Vec<Block>; 2]>);
impl Index {
    pub fn source(file: &File) -> Self {
        Self(vec![[Vec::new(), blocks(file, Side::Source)]])
    }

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
                break;
            }
            let mut matches = Vec::new();
            for (side, blocks) in [Side::Base, Side::Source].into_iter().zip(&self.0[file]) {
                for block in blocks {
                    let row_at = |i| block.rows.partition_point(|&(offset, _)| offset <= i) - 1;
                    for (i, m) in pattern.find_iter(&block.text).enumerate() {
                        if i % 1024 == 0 && !current() {
                            return Ok(Results::default());
                        }
                        let start = row_at(m.start());
                        let end = row_at(m.end());
                        let (from, first) = block.rows[start];
                        let (to, last) = block.rows[end];
                        matches.push((
                            Hit {
                                file,
                                side,
                                first,
                                last,
                                start: m.start() - from,
                                end: m.end() - to,
                                shared: false,
                            },
                            &block.rows[start..=end],
                        ));
                    }
                }
            }
            matches.sort_by_key(|(h, _)| h.key());
            let mut matches = matches.into_iter().peekable();
            while let Some((mut hit, rows)) = matches.next() {
                // Shared context has the same original row IDs on both sides, even across a hunk.
                if matches
                    .next_if(|(other, other_rows)| {
                        other.side != hit.side
                            && other.key() == hit.key()
                            && rows.iter().map(|r| r.1).eq(other_rows.iter().map(|r| r.1))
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
