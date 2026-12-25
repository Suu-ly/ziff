use super::{Position, Snapshot, Target};
use crate::{
    git::Review,
    store::{Note, Pos, Side, State},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, Hash, Eq, PartialEq)]
pub struct ImportId {
    pub provider: String,
    pub(crate) checkout: PathBuf,
    pub target: Target,
    thread: String,
    comment: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub id: ImportId,
    pub author: String,
    pub label: String,
    original: String,
    pub local_resolution: bool,
    pub outdated: bool,
}

// Positions use one-based editor columns. Snap an invalid surrogate boundary
// to the start of the scalar rather than slicing a UTF-8 code point.
fn column(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > offset {
            return i;
        }
    }
    text.len()
}

impl Position {
    // An explicit local write must not inherit the importer's best-effort
    // fallback to another path, a nearby column, or an outdated note.
    pub(crate) fn exact_note(&self, review: &Review) -> Option<Note> {
        let side = self.side?;
        let path = self.path.as_ref()?;
        let mut matching = review.files.iter().enumerate().filter(|(_, f)| match side {
            Side::Source => f.path == *path && f.status != 'D',
            Side::Base => f.before == *path && f.status != 'A',
        });
        let (file, f) = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        let position = |number: usize, col: Option<usize>, end: bool| {
            let line = f
                .lines
                .iter()
                .position(|l| side.number(l) == Some(number))?;
            let row = &f.lines[line];
            let byte = if let Some(col) = col {
                let offset = col.checked_sub(1)?;
                let byte = column(&row.text, offset);
                if row.text[..byte].encode_utf16().count() != offset {
                    return None;
                }
                byte
            } else if end {
                row.selection_end()
            } else {
                0
            };
            Some(Pos {
                file,
                side,
                line,
                byte,
            })
        };
        let from = position(self.start_line?, self.start_column, false)?;
        let to = position(self.end_line?, self.end_column, true)?;
        if (from.line, from.byte) >= (to.line, to.byte) {
            return None;
        }
        Note::from_range(review, from, to)
    }

    fn current(&self, review: &Review) -> bool {
        // Providers can remap a thread between successive review versions. The
        // opposite commit in that pair need not be the current merge base.
        match (self.side, &self.new_commit_id, &self.old_commit_id) {
            (Some(Side::Source), Some(id), _) => id == &review.head,
            (Some(Side::Base), _, Some(id)) => id == &review.base,
            (_, Some(id), _) => id == &review.head,
            (_, _, Some(id)) => id == &review.base,
            _ => true,
        }
    }

    fn anchor(&self, review: &Review, path: &Path, side: Side) -> Option<Note> {
        let (file, f) = review.files.iter().enumerate().find(|(_, f)| match side {
            Side::Base => f.before == path || (f.status == 'R' && f.path == path),
            Side::Source => f.path == path || (f.status == 'R' && f.before == path),
        })?;
        let row = |n| f.lines.iter().position(|line| side.number(line) == Some(n));
        let first = self.start_line?;
        let start = row(first)?;
        let end = row(self.end_line.filter(|&n| n >= first).unwrap_or(first))?;
        let from = &f.lines[start].text;
        let to = &f.lines[end].text;
        let mut a = self
            .start_column
            .and_then(|c| c.checked_sub(1))
            .map_or(0, |c| column(from, c));
        let mut b = self
            .end_column
            .and_then(|c| c.checked_sub(1))
            .map_or(to.len(), |c| column(to, c));
        if start == end && a >= b {
            a = 0;
            b = f.lines[end].selection_end();
        }
        Note::from_range(
            review,
            Pos {
                file,
                side,
                line: start,
                byte: a,
            },
            Pos {
                file,
                side,
                line: end,
                byte: b,
            },
        )
    }

    fn note(&self, review: &Review, outdated: bool) -> Option<Note> {
        let path = self.path.as_deref()?;
        let side = self.side?;
        let first = self.start_line.filter(|&n| n > 0)?;
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return None;
        }
        if !outdated
            && self.current(review)
            && let Some(note) = self.anchor(review, path, side)
        {
            return Some(note);
        }
        // Never reattach a stale position to whatever happens to be at the same line.
        let rev = match side {
            Side::Source => self.new_commit_id.as_ref().unwrap_or(&review.head),
            Side::Base => self.old_commit_id.as_ref().unwrap_or(&review.base),
        };
        Some(Note {
            row_id: None,
            whole_file: false,
            repo: review.root.clone(),
            source: review.source.clone(),
            target: review.target.clone(),
            rev: rev.clone(),
            path: path.to_path_buf(),
            side,
            first,
            last: self.end_line.unwrap_or(first).max(first),
            base_is_target: false,
            start_col: 0,
            end_col: 0,
            full_lines: vec![],
            excerpt: String::new(),
            preceding: None,
            following: None,
            comment: String::new(),
            resolved: true,
            origin: None,
        })
    }
}

impl Snapshot {
    pub(crate) fn notes(
        &self,
        review: &Review,
        provider: &str,
        target: &Target,
        label: &str,
    ) -> Vec<Note> {
        let mut notes = Vec::new();
        for thread in self.discussions.iter().flatten() {
            let positions = thread.positions.iter();
            let Some(template) = positions
                .clone()
                .filter(|p| p.current(review))
                .chain(positions)
                .find_map(|p| p.note(review, thread.outdated))
            else {
                continue;
            };
            for comment in &thread.comments {
                let mut note = template.clone();
                note.comment = comment.content.clone();
                note.resolved |= thread.resolved;
                note.origin = Some(Origin {
                    id: ImportId {
                        checkout: review.root.clone(),
                        provider: provider.into(),
                        target: target.clone(),
                        thread: thread.id.clone(),
                        comment: comment.id.clone(),
                    },
                    author: comment.author.clone(),
                    label: label.into(),
                    original: note.comment.clone(),
                    local_resolution: false,
                    outdated: note.full_lines.is_empty(),
                });
                notes.push(note);
            }
        }
        notes
    }
}

/// Apply provider updates after local overrides and report whether the result changed.
pub fn import_notes(state: &mut State, incoming: Vec<Note>) -> bool {
    let indices: HashMap<_, _> = state
        .notes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((&n.origin.as_ref()?.id, i)))
        .collect();
    let mut seen = HashSet::new();
    let mut slots = Vec::new();
    let mut updated = Vec::new();
    for mut note in incoming {
        let origin = note.origin.as_mut().expect("an imported note");
        if state.deleted_imports.contains(&origin.id) || !seen.insert(origin.id.clone()) {
            continue;
        }
        if let Some(&i) = indices.get(&origin.id) {
            let old = &state.notes[i];
            let previous = old.origin.as_ref().unwrap();
            note.row_id = old.row_id;
            if old.comment != previous.original {
                note.comment.clone_from(&old.comment);
            }
            if previous.local_resolution {
                origin.local_resolution = true;
                note.resolved = origin.outdated || old.resolved;
            }
            slots.push(i);
        }
        updated.push(note);
    }
    // Fill existing imported slots in thread order so replies stay grouped.
    // Indices of unrelated local notes and other reviews remain stable.
    slots.sort_unstable();
    if slots.iter().map(|&i| &state.notes[i]).eq(&updated) {
        return false;
    }
    let mut updated = updated.into_iter();
    for slot in slots {
        state.notes[slot] = updated.next().unwrap();
    }
    state.notes.extend(updated);
    true
}
