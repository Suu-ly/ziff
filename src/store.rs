use crate::annotations::Anchor;
use crate::git::{File, Line, Review};
use anyhow::{Context, Result, anyhow};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const DEFAULT_EXCLUDE: &str = "";
pub const PRESETS: [(&str, &str); 5] = [
    (
        "Tests and specs",
        "**/{test,tests,spec,specs,__tests__,__snapshots__}/**,*.{spec,test}.*,*.snap",
    ),
    (
        "Agent Markdown",
        "AGENTS.md,CLAUDE.md,**/{.agents,.claude,.cursor}/**/*.md",
    ),
    (
        "Lockfiles",
        "pnpm-lock.yaml,package-lock.json,package.lock.json,yarn.lock,Cargo.lock,bun.lock,bun.lockb",
    ),
    (
        "Ignore files",
        ".gitignore,.npmignore,.prettierignore,.eslintignore,.dockerignore",
    ),
    (
        "Project scaffolding",
        "rush-project.json,rstack.lint.json,tsconfig.json,.editorconfig",
    ),
];

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ReviewedFiles(Vec<BranchChecklist>);

#[derive(Clone, Serialize, Deserialize)]
struct BranchChecklist {
    repo: PathBuf,
    source: String,
    target: String,
    files: BTreeMap<String, ReviewedVersion>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct ReviewedVersion {
    original_path: String,
    objects_and_modes: String,
}

// Preserve arbitrary Git path bytes, including tabs and invalid UTF-8, in JSON keys.
pub(crate) fn path_key(path: &Path) -> String {
    path.as_os_str()
        .as_encoded_bytes()
        .escape_ascii()
        .to_string()
}

impl BranchChecklist {
    fn belongs(&self, review: &Review) -> bool {
        self.repo == review.root && self.source == review.source && self.target == review.target
    }
}

impl ReviewedFiles {
    pub fn matching(&self, review: &Review) -> HashSet<usize> {
        let Some(list) = self.0.iter().find(|list| list.belongs(review)) else {
            return HashSet::new();
        };
        review
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, file)| {
                let known = list.files.get(&path_key(&file.path))?;
                (known.objects_and_modes == file.versions
                    && known.original_path == path_key(&file.before))
                .then_some(i)
            })
            .collect()
    }

    pub fn set(&mut self, review: &Review, index: usize, checked: bool) {
        let file = &review.files[index];
        let list = match self.0.iter_mut().find(|list| list.belongs(review)) {
            Some(list) => list,
            None if checked => {
                self.0.push(BranchChecklist {
                    repo: review.root.clone(),
                    source: review.source.clone(),
                    target: review.target.clone(),
                    files: BTreeMap::new(),
                });
                self.0.last_mut().unwrap()
            }
            None => return,
        };
        let path = path_key(&file.path);
        if checked {
            list.files.insert(
                path,
                ReviewedVersion {
                    original_path: path_key(&file.before),
                    objects_and_modes: file.versions.clone(),
                },
            );
        } else {
            list.files.remove(&path);
            self.0.retain(|list| !list.files.is_empty());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Animation {
    Workspace,
    Floating,
    Side,
}

impl Animation {
    pub const ALL: [Self; 3] = [Self::Workspace, Self::Floating, Self::Side];
    pub fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Diff / File transitions",
            Self::Floating => "Floating panels",
            Self::Side => "Side panels",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Animations {
    pub workspace: bool,
    pub floating: bool,
    pub side: bool,
}

impl Default for Animations {
    fn default() -> Self {
        Self {
            workspace: true,
            floating: true,
            side: true,
        }
    }
}

impl Animations {
    pub fn preference(&mut self, kind: Animation) -> &mut bool {
        match kind {
            Animation::Workspace => &mut self.workspace,
            Animation::Floating => &mut self.floating,
            Animation::Side => &mut self.side,
        }
    }
}

/// The viewer keeps the current comparison alongside its independent preferences.
/// Flattening preserves the original, combined review.json input format.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    #[serde(flatten)]
    pub preferences: Preferences,
    pub notes: Vec<Note>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    pub deleted_imports: HashSet<crate::integration::ImportId>,
    pub reviewed: ReviewedFiles,
    #[serde(skip_serializing_if = "crate::groups::SavedGroups::is_empty")]
    pub(crate) groups: crate::groups::SavedGroups,
}

impl std::ops::Deref for State {
    type Target = Preferences;
    fn deref(&self) -> &Preferences {
        &self.preferences
    }
}
impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Preferences {
        &mut self.preferences
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub repo: PathBuf,
    pub theme: String,
    pub zoom: crate::zoom::Zoom,
    pub shortcuts: crate::shortcuts::Bindings,
    #[serde(flatten)]
    pub interface_colors: crate::theme::InterfaceColors,
    pub remembered_colors: crate::theme::InterfaceColors,
    pub animations: Animations,
    pub show_line_signs: bool,
    pub show_folder_line_counts: bool,
    pub always_open_definitions_in_file_view: bool,
    pub cycle_recent_tabs: bool,
    pub interface_font: crate::fonts::InterfaceFont,
    pub editor: String,
    pub code_font: String,
    pub split: bool,
    pub sidebar_width: f32,
    pub include: String,
    pub exclude: String,
    pub presets: [bool; 5],
    pub show_reviewed: bool,
    pub show_whitespace: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            repo: PathBuf::new(),
            interface_font: Default::default(),
            zoom: Default::default(),
            shortcuts: Default::default(),
            theme: crate::theme::THEMES[0].into(),
            interface_colors: Default::default(),
            remembered_colors: Default::default(),
            animations: Default::default(),
            show_line_signs: false,
            show_folder_line_counts: true,
            always_open_definitions_in_file_view: false,
            cycle_recent_tabs: false,
            editor: "Cursor".into(),
            code_font: crate::fonts::DEFAULT_CODE.into(),
            split: true,
            sidebar_width: 300.,
            include: String::new(),
            exclude: DEFAULT_EXCLUDE.into(),
            presets: [true, true, true, true, true],
            show_reviewed: true,
            show_whitespace: false,
        }
    }
}
pub fn support() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library/Application Support/Ziff")
}

pub(crate) fn diffuse_support(dir: &Path) -> Option<PathBuf> {
    dir.ends_with("Ziff").then(|| dir.with_file_name("Diffuse"))
}

mod database;
mod maintenance;
mod profiles;
mod recovery;
mod storage;
#[cfg(test)]
mod tests;
pub(crate) mod workspace;
pub(crate) use database::Change;
pub(crate) use profiles::directory as profile_directory;
#[cfg(test)]
pub(crate) use profiles::load_profile;
pub(crate) use storage::{Profile, Storage};

/// Read the persisted profile without opening a viewer or migrating legacy data.
#[cfg(feature = "test-support")]
pub fn test_saved_review(dir: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(database::read_all(dir)?)?)
}

#[cfg(test)]
impl State {
    pub fn for_repo(repo: &Path) -> Self {
        Self {
            preferences: Preferences {
                repo: repo.to_owned(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Fixtures use the legacy format until opened by the real profile loader.
    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;
        fs::write(dir.join("review.json"), serde_json::to_vec(self)?)?;
        Ok(())
    }

    pub fn load(dir: &Path) -> Result<Self> {
        if dir.join("reviews.sqlite").is_file() {
            return database::read_all(dir);
        }
        match fs::read(dir.join("review.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(e.into()),
        }
    }
}

fn compile(value: &str) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    let mut begin = 0;
    let mut depth = 0i32;
    let mut escaped = false;
    let mut bracket = false;
    for (i, c) in value
        .char_indices()
        .chain(std::iter::once((value.len(), ',')))
    {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => bracket = true,
            ']' => bracket = false,
            '{' if !bracket => depth += 1,
            '}' if !bracket => depth -= 1,
            ',' if !bracket && depth == 0 => {
                let pat = value[begin..i].trim();
                begin = i + 1;
                if pat.is_empty() {
                    continue;
                }
                let anchored = pat.starts_with("./") || pat.starts_with('/');
                let pat = pat
                    .trim_start_matches("./")
                    .trim_start_matches('/')
                    .trim_end_matches('/');
                let pattern = if anchored || pat.starts_with("**/") {
                    pat.to_string()
                } else {
                    format!("**/{pat}")
                };
                for glob in [pattern.clone(), format!("{pattern}/**")] {
                    builder.add(GlobBuilder::new(&glob).literal_separator(true).build()?);
                }
            }
            _ => {}
        }
    }
    if depth != 0 || bracket || begin <= value.len() {
        return Err(anyhow!("Incomplete glob pattern"));
    }
    Ok(builder.build()?)
}
pub struct Filter {
    include: GlobSet,
    exclude: GlobSet,
    presets: Vec<&'static GlobSet>,
}
impl Filter {
    pub fn new(state: &State) -> Result<Self> {
        Self::patterns(&state.include, &state.exclude, state.presets)
    }
    pub fn patterns(include: &str, exclude: &str, enabled: [bool; 5]) -> Result<Self> {
        static COMPILED: std::sync::LazyLock<[GlobSet; 5]> = std::sync::LazyLock::new(|| {
            PRESETS.map(|(_, pattern)| compile(pattern).expect("bundled filter preset"))
        });
        Ok(Self {
            include: compile(include)?,
            exclude: compile(exclude)?,
            presets: COMPILED
                .iter()
                .zip(enabled)
                .filter_map(|(set, on)| on.then_some(set))
                .collect(),
        })
    }
    pub fn accepts(&self, p: &Path) -> bool {
        (self.include.is_empty() || self.include.is_match(p))
            && !self.exclude.is_match(p)
            && !self.presets.iter().any(|g| g.is_match(p))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Base,
    Source,
}
impl Side {
    pub fn number(self, l: &Line) -> Option<usize> {
        match self {
            Self::Base => l.old,
            Self::Source => l.new,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Source => "source",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub file: usize,
    pub side: Side,
    pub line: usize,
    pub byte: usize,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    #[serde(skip)]
    pub(crate) row_id: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_file: bool,
    pub repo: PathBuf,
    pub source: String,
    pub target: String,
    pub rev: String,
    #[serde(default)]
    pub(crate) base_is_target: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::integration::Origin>,
    pub path: PathBuf,
    pub side: Side,
    pub first: usize,
    pub last: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub excerpt: String,
    pub full_lines: Vec<String>,
    pub preceding: Option<String>,
    pub following: Option<String>,
    pub comment: String,
    pub resolved: bool,
}
pub struct NoteLocation<'a> {
    pub path: &'a Path,
    pub first: usize,
    pub last: usize,
    base: Option<(&'a str, &'a str, bool)>,
}

impl Note {
    pub fn attributed_comment(&self) -> String {
        match &self.origin {
            Some(origin) => format!("{} · {}\n{}", origin.author, origin.label, self.comment),
            None => self.comment.clone(),
        }
    }
    pub fn belongs(&self, r: &Review, session: Option<&crate::integration::ReviewSession>) -> bool {
        self.repo == r.root
            && self.source == r.source
            && self.target == r.target
            && self.origin.as_ref().is_none_or(|o| {
                session.is_none_or(|s| s.target == o.id.target && s.provider == o.id.provider)
            })
    }
    pub fn file_is_deleted(&self, review: &Review, anchor: Option<Anchor>) -> bool {
        if let Some(anchor) = anchor {
            return review.files[anchor.file()].is_deleted();
        }
        // An outdated note can still refer to a path deleted in this comparison.
        review
            .files
            .iter()
            .any(|file| file.is_deleted() && file.path == self.path)
    }
    pub fn for_file(r: &Review, file: usize) -> Self {
        let file = &r.files[file];
        let side = if file.is_deleted() {
            Side::Base
        } else {
            Side::Source
        };
        Self::for_file_side(r, file, side)
    }
    fn for_file_side(r: &Review, file: &File, side: Side) -> Self {
        let (rev, path) = match side {
            Side::Base => (&r.base, &file.before),
            Side::Source => (&r.head, &file.path),
        };
        Self {
            row_id: None,
            whole_file: true,
            repo: r.root.clone(),
            source: r.source.clone(),
            target: r.target.clone(),
            rev: rev.clone(),
            path: path.clone(),
            origin: None,
            base_is_target: r.pins.exact() && side == Side::Base,
            side,
            first: 0,
            last: 0,
            start_col: 0,
            end_col: 0,
            excerpt: String::new(),
            full_lines: Vec::new(),
            preceding: None,
            following: None,
            comment: String::new(),
            resolved: false,
        }
    }
    pub fn from_range(r: &Review, a: Pos, b: Pos) -> Option<Self> {
        if (a.file, a.side) != (b.file, b.side) {
            return None;
        }
        let (a, b) = if (a.line, a.byte) <= (b.line, b.byte) {
            (a, b)
        } else {
            (b, a)
        };
        let f = r.files.get(a.file)?;
        let first = a.side.number(f.lines.get(a.line)?)?;
        let last = a.side.number(f.lines.get(b.line)?)?;
        let full_lines: Vec<_> = f.lines[a.line..=b.line]
            .iter()
            .filter(|l| a.side.number(l).is_some())
            .map(|l| l.text.to_string())
            .collect();
        if full_lines.len() != last - first + 1 {
            return None;
        }
        let mut excerpt = full_lines.clone();
        let tail = excerpt.last_mut()?;
        tail.truncate(b.byte.min(tail.len()));
        let head = excerpt.first_mut()?;
        *head = head.get(a.byte..)?.to_string();
        let excerpt = excerpt.join("\n");
        let excerpt = if excerpt.is_empty() {
            if b.byte <= f.lines[b.line].text.len() || !f.lines[b.line].has_newline {
                return None;
            }
            "\n".to_owned()
        } else {
            excerpt
        };
        let nearby = |n: usize| {
            f.lines
                .iter()
                .find(|l| a.side.number(l) == Some(n))
                .map(|l| l.text.to_string())
        };
        Some(Self {
            whole_file: false,
            first,
            last,
            start_col: a.byte,
            end_col: b.byte.min(f.lines[b.line].text.len()),
            excerpt,
            full_lines,
            preceding: nearby(first.saturating_sub(1)),
            following: nearby(last + 1),
            ..Self::for_file_side(r, f, a.side)
        })
    }
    pub fn locate(&self, r: &Review) -> Option<Anchor> {
        if self.whole_file {
            return r
                .files
                .iter()
                .position(|f| f.path == self.path)
                .map(Anchor::File);
        }
        let fi = r.files.iter().position(|f| {
            if self.side == Side::Base {
                f.before == self.path
            } else {
                f.path == self.path || f.before == self.path
            }
        })?;
        self.locate_in_file(r, fi)
    }
    pub(crate) fn locate_in_file(&self, r: &Review, fi: usize) -> Option<Anchor> {
        if self.origin.as_ref().is_some_and(|o| o.outdated) {
            return None;
        }
        let f = r.files.get(fi)?;
        if self.whole_file {
            return Some(Anchor::File(fi));
        }
        let (rev, path) = match self.side {
            Side::Base => (&r.base, &f.before),
            Side::Source => (&r.head, &f.path),
        };
        // A provider can move a discussion even when both revisions stay fixed.
        let same = self.rev == *rev && (self.origin.is_none() || self.path == *path);
        let rows: Vec<_> = f
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| Some((i, self.side.number(l)?, l.text.as_str())))
            .collect();
        let mut matches = rows
            .windows(self.full_lines.len().max(1))
            .enumerate()
            .filter(|(offset, chunk)| {
                let (idx, n, _) = chunk[0];
                let last = chunk.last().unwrap();
                n + chunk.len() - 1 == last.1
                    && chunk
                        .iter()
                        .map(|v| v.2)
                        .eq(self.full_lines.iter().map(String::as_str))
                    && if same {
                        n == self.first
                    } else {
                        self.preceding.as_deref().is_none_or(|s| {
                            offset
                                .checked_sub(1)
                                .and_then(|p| rows.get(p))
                                .is_some_and(|r| r.1 + 1 == n && r.2 == s)
                        }) && self.following.as_deref().is_none_or(|s| {
                            rows.get(offset + chunk.len())
                                .is_some_and(|r| r.1 == last.1 + 1 && r.2 == s)
                        }) && idx < f.lines.len()
                    }
            });
        let (_, chunk) = matches.next()?;
        let found = Anchor::Lines(fi, chunk[0].0, chunk.last()?.0);
        matches.next().is_none().then_some(found)
    }
    pub fn location<'a>(&'a self, review: &'a Review, anchor: Option<Anchor>) -> NoteLocation<'a> {
        let is_base = self.side == Side::Base;
        if let Some(Anchor::Lines(fi, a, b)) = anchor {
            let f = &review.files[fi];
            if let (Some(first), Some(last)) =
                (self.side.number(&f.lines[a]), self.side.number(&f.lines[b]))
            {
                return NoteLocation {
                    path: if is_base { &f.before } else { &f.path },
                    first,
                    last,
                    base: is_base.then_some((&review.target, &review.base, review.pins.exact())),
                };
            }
        }
        NoteLocation {
            path: &self.path,
            first: self.first,
            last: self.last,
            base: is_base.then_some((&self.target, &self.rev, self.base_is_target)),
        }
    }
    pub fn format(&self, r: &Review, anchor: Option<Anchor>) -> String {
        let NoteLocation {
            path,
            first,
            last,
            base,
        } = self.location(r, anchor);
        if self.whole_file {
            return format!(
                "File: {}\nReviewer note: {}",
                path.display(),
                self.attributed_comment()
            );
        }
        let range = if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        };
        let mut text = format!("File: {}:{range}\n", path.display());
        if let Some((branch, rev, is_target)) = base {
            let kind = if is_target {
                "target commit"
            } else {
                "merge base"
            };
            if r.local_revision(rev) {
                text.push_str(&format!("Base: {branch} ({})\n", r.revision_label(rev)));
            } else {
                text.push_str(&format!("Base: {branch} ({kind} {rev})\n"));
            }
        }
        text.push_str("Reviewer note: ");
        text.push_str(&self.attributed_comment());
        text
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

impl Totals {
    pub fn record(&mut self, (added, removed): (usize, usize)) {
        self.files += 1;
        self.added += added;
        self.removed += removed;
    }
}
