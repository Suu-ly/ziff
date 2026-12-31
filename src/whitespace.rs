//! A display-only alignment. Every cell still points into the original Git patch.
use crate::git::{self, ContextGap, File, Kind, Line};
use crate::store::Side;
use anyhow::Result;
use git2::{DiffOptions, Patch};
use std::ops::Range;

pub type Cells = (Option<usize>, Option<usize>);

#[derive(Debug, Default)]
pub struct WhitespaceDiff {
    pub unified: Vec<Cells>,
    pub split: Vec<(usize, Cells)>,
    pub gaps: Vec<ContextGap>,
    pub counts: (usize, usize),
    pub hides_indentation: bool,
    changed: [Vec<bool>; 2],
}

impl File {
    pub(crate) fn source_line_at(
        &self,
        row: usize,
        projection: Option<&WhitespaceDiff>,
    ) -> Option<usize> {
        self.lines
            .get(row)?
            .new
            .or_else(|| paired_source_line(self, projection, row))
    }
}

// Unified replacements use the same alignment as split rows. A pure deletion
// falls back to the closest surviving row, preferring the next on a tie.
fn paired_source_line(
    file: &File,
    projection: Option<&WhitespaceDiff>,
    row: usize,
) -> Option<usize> {
    let (at, count) = if let Some(diff) = projection {
        (
            diff.split
                .iter()
                .position(|(_, cells)| cells.0 == Some(row))?,
            diff.split.len(),
        )
    } else {
        // The first occupied cell of each raw pair follows patch order.
        (
            file.paired
                .binary_search_by_key(&Some(row), |(a, b)| a.or(*b))
                .ok()?,
            file.paired.len(),
        )
    };
    let source = |i: usize| {
        let cells = match projection {
            Some(diff) => diff.split.get(i)?.1,
            None => *file.paired.get(i)?,
        };
        file.lines.get(cells.1?)?.new
    };
    (0..count).find_map(|distance| {
        source(at + distance).or_else(|| at.checked_sub(distance).and_then(source))
    })
}

struct Snapshot {
    text: String,
    // Nonblank lines in revision order, with their original diff IDs.
    ids: Vec<usize>,
}

impl Snapshot {
    fn new(lines: &[Line], side: Side, reveal: &[Range<usize>]) -> Self {
        let mut view = Self {
            text: String::new(),
            ids: vec![],
        };
        for (id, line) in lines
            .iter()
            .enumerate()
            .filter(|(_, l)| side.number(l).is_some())
        {
            let key = line.text.trim_matches([' ', '\t']);
            let expose = reveal.iter().any(|r| r.contains(&id));
            if expose || !key.is_empty() {
                view.ids.push(id);
                // Context IDs are shared by the two revisions. Changed IDs are distinct.
                if expose {
                    view.text.push_str(&format!("!{id}"));
                } else {
                    view.text.push('=');
                    view.text.push_str(key);
                }
                view.text.push('\n');
            }
        }
        view
    }
}

fn hunk_range(start: u32, count: u32) -> Range<usize> {
    let start = start as usize - usize::from(count != 0);
    start..start + count as usize
}

// Nonblank matches are the anchors. Blank lines can never cause a substantive
// line to look changed, even when a large blank run moves across it.
fn align(
    old: &Snapshot,
    new: &Snapshot,
    lines: &[Line],
    reveal: &[Range<usize>],
) -> Result<Vec<Cells>> {
    let mut options = DiffOptions::new();
    options.context_lines(0).interhunk_lines(0).force_text(true);
    let patch = Patch::from_buffers(
        old.text.as_bytes(),
        None,
        new.text.as_bytes(),
        None,
        Some(&mut options),
    )?;
    let mut matches = Vec::new();
    let (mut a, mut b) = (0, 0);
    for i in 0..patch.num_hunks() {
        let (h, _) = patch.hunk(i)?;
        let before = hunk_range(h.old_start(), h.old_lines());
        let after = hunk_range(h.new_start(), h.new_lines());
        matches.extend((a..before.start).zip(b..after.start));
        (a, b) = (before.end, after.end);
    }
    matches.extend((a..old.ids.len()).zip(b..new.ids.len()));
    matches.push((old.ids.len(), new.ids.len()));
    let mut rows = Vec::new();
    let mut raw_start = 0;
    (a, b) = (0, 0);
    for (left, right) in matches {
        let old_id = old.ids.get(left).copied();
        let new_id = new.ids.get(right).copied();
        let end = old_id.zip(new_id).map_or(lines.len(), |(l, r)| l.min(r));
        let blanks = (raw_start..end).filter(|&i| {
            lines[i].kind == Kind::Context
                && lines[i].text.trim_matches([' ', '\t']).is_empty()
                && !reveal.iter().any(|r| r.contains(&i))
        });
        append_changes(&mut rows, &old.ids[a..left], &new.ids[b..right], blanks);
        if let (Some(l), Some(r)) = (old_id, new_id) {
            rows.push((Some(l), Some(r)));
            raw_start = l.max(r) + 1;
            (a, b) = (left + 1, right + 1);
        }
    }
    Ok(rows)
}

// Preserve unchanged blank context in its original position on each side.
fn append_changes(
    rows: &mut Vec<Cells>,
    mut lost: &[usize],
    mut gained: &[usize],
    blanks: impl Iterator<Item = usize>,
) {
    for blank in blanks {
        let (before, rest) = lost.split_at(lost.partition_point(|&i| i < blank));
        rows.extend(before.iter().map(|&i| (Some(i), None)));
        lost = rest;
        let (after, rest) = gained.split_at(gained.partition_point(|&i| i < blank));
        rows.extend(after.iter().map(|&i| (None, Some(i))));
        gained = rest;
        rows.push((Some(blank), Some(blank)));
    }
    rows.extend(lost.iter().map(|&id| (Some(id), None)));
    rows.extend(gained.iter().map(|&id| (None, Some(id))));
}

fn cell_kind(cells: &Cells) -> Kind {
    match cells {
        (Some(_), Some(_)) => Kind::Context,
        (Some(_), None) => Kind::Delete,
        (None, Some(_)) => Kind::Add,
        (None, None) => unreachable!("a diff row has at least one side"),
    }
}

impl WhitespaceDiff {
    pub fn summary(&self) -> Self {
        Self {
            counts: self.counts,
            hides_indentation: self.hides_indentation,
            ..Default::default()
        }
    }

    pub fn build(file: &File) -> Result<Option<Self>> {
        Self::with_reveal(file, &[])
    }
    pub fn with_reveal(file: &File, reveal: &[Range<usize>]) -> Result<Option<Self>> {
        if file.binary
            || !file.lines.iter().any(|l| {
                matches!(l.kind, Kind::Add | Kind::Delete)
                    && (l.text.is_empty() || l.text.trim_matches([' ', '\t']).len() != l.text.len())
            })
        {
            return Ok(None);
        }
        let old = Snapshot::new(&file.lines, Side::Base, reveal);
        let new = Snapshot::new(&file.lines, Side::Source, reveal);
        let rows = align(&old, &new, &file.lines, reveal)?;
        let mut counts = (0, 0);
        let mut changed = [vec![false; file.lines.len()], vec![false; file.lines.len()]];
        for &(a, b) in &rows {
            match (a, b) {
                (Some(id), None) => {
                    changed[0][id] = true;
                    counts.1 += 1;
                }
                (None, Some(id)) => {
                    changed[1][id] = true;
                    counts.0 += 1;
                }
                _ => {}
            }
        }
        if counts == (file.added, file.removed)
            && file.lines.iter().enumerate().all(|(i, l)| {
                changed[0][i] == (l.kind == Kind::Delete) && changed[1][i] == (l.kind == Kind::Add)
            })
        {
            return Ok(None);
        }
        let hides_indentation = [&file.path, &file.before].into_iter().any(|path| {
            path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "py" | "pyi" | "yaml" | "yml"
                )
            })
        }) && rows.iter().any(|&(a, b)| {
            let (Some(a), Some(b)) = (a, b) else {
                return false;
            };
            if a == b {
                return false;
            }
            let indent = |i: usize| {
                let text = file.lines[i].text.as_str();
                &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
            };
            indent(a) != indent(b)
        });
        let gaps = git::context_gaps(&rows, cell_kind);
        let split = git::paired_rows(&rows, cell_kind)
            .into_iter()
            .map(|(a, b)| {
                (
                    a.or(b).unwrap(),
                    (a.and_then(|i| rows[i].0), b.and_then(|i| rows[i].1)),
                )
            })
            .collect();
        Ok(Some(Self {
            unified: rows,
            split,
            gaps,
            counts,
            hides_indentation,
            changed,
        }))
    }

    pub fn material(&self, side: Side, raw_id: usize) -> bool {
        self.changed[usize::from(side == Side::Source)][raw_id]
    }
    pub fn original_range_needed(&self, range: Range<usize>, side: Side, lines: &[Line]) -> bool {
        let relevant = range.filter(|&i| side.number(&lines[i]).is_some());
        let mut displayed = self
            .unified
            .iter()
            .filter_map(|cells| match side {
                Side::Base => cells.0,
                Side::Source => cells.1,
            })
            .peekable();
        for id in relevant {
            while displayed.next_if(|&i| i < id).is_some() {}
            if displayed.peek() != Some(&id)
                || (lines[id].kind != Kind::Context && !self.material(side, id))
            {
                return true;
            }
        }
        false
    }
    pub fn positions(&self, original: Range<usize>) -> Range<usize> {
        self.matching_positions(|(a, b)| {
            a.is_some_and(|i| original.contains(&i)) || b.is_some_and(|i| original.contains(&i))
        })
    }
    // The same raw line can be aligned with different rows on the two sides.
    pub fn side_positions(&self, original: Range<usize>, side: Side) -> Range<usize> {
        self.matching_positions(|(a, b)| {
            let cell = match side {
                Side::Base => a,
                Side::Source => b,
            };
            cell.is_some_and(|i| original.contains(&i))
        })
    }
    fn matching_positions(&self, include: impl Fn(Cells) -> bool) -> Range<usize> {
        let mut found = self
            .unified
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, cells)| include(*cells));
        let Some((first, _)) = found.next() else {
            return 0..0;
        };
        first..found.next_back().map_or(first + 1, |(i, _)| i + 1)
    }
}
