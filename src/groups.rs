//! Review identities and file membership are independent of the current filters,
//! UI row numbers, and the contents used for the reviewed-file checklist.
use crate::{
    git::{Review, WORKTREE},
    integration::{ReviewSession, Target},
    store::path_key,
    worktrees::Checkout,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
};

pub(crate) const UNASSIGNED: usize = 0;
pub(crate) const UNASSIGNED_NAME: &str = "Unassigned";

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Scope {
    MergeRequest {
        provider: String,
        target: Target,
    },
    Branches {
        root: PathBuf,
        source: String,
        target: String,
        // Omit this field for ongoing reviews. The serialized branch key also
        // identifies notes and checklists in databases created before v2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revisions: Option<[GroupRevision; 2]>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum GroupRevision {
    Latest,
    Commit(String),
    Worktree { path: String, head: String },
}

impl GroupRevision {
    fn local_side(pin: Option<&str>, checkout: &Checkout, commit: &str) -> Self {
        match pin {
            Some(WORKTREE) => {
                // Worktree selections can only be mounted after a successful capture.
                let Checkout::Available(tree) = checkout else {
                    unreachable!("missing captured checkout")
                };
                Self::Worktree {
                    path: path_key(&tree.path),
                    head: commit.into(),
                }
            }
            Some(_) => Self::Commit(commit.into()),
            None => Self::Latest,
        }
    }

    fn for_review(review: &Review) -> Option<[Self; 2]> {
        let source = review.pins.source.as_deref();
        let target = review.pins.target.as_deref();
        if source == Some(WORKTREE) || target == Some(WORKTREE) {
            // Temporary snapshot IDs change with every edit. Use the underlying HEAD.
            Some([
                Self::local_side(source, &review.source_checkout, &review.source_commit),
                Self::local_side(target, &review.target_checkout, &review.target_tip),
            ])
        } else if review.pins.exact() {
            // Auto and explicit pins for the same displayed diff share a group list.
            Some([
                Self::Commit(review.head.clone()),
                Self::Commit(review.base.clone()),
            ])
        } else {
            None
        }
    }
}

impl Scope {
    pub fn worktrees(&self) -> impl Iterator<Item = (&str, &str)> {
        let sides = match self {
            Self::Branches {
                revisions: Some(sides),
                ..
            } => sides.as_slice(),
            _ => &[],
        };
        sides.iter().filter_map(|side| match side {
            GroupRevision::Worktree { path, head } => Some((path.as_str(), head.as_str())),
            _ => None,
        })
    }

    pub fn for_review(review: &Review, session: Option<&ReviewSession>) -> Self {
        match session {
            Some(s) => Self::MergeRequest {
                provider: s.provider.into(),
                target: s.target.clone(),
            },
            None => Self::Branches {
                root: review.root.clone(),
                source: review.source.clone(),
                target: review.target.clone(),
                revisions: GroupRevision::for_review(review),
            },
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SavedGroups(pub(crate) Vec<(Scope, Groups)>);

impl SavedGroups {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn load(&self, scope: &Scope) -> Groups {
        self.0
            .iter()
            .find(|(key, _)| key == scope)
            .map(|(_, groups)| groups.clone())
            .unwrap_or_default()
    }

    pub fn replace(&mut self, scope: &Scope, next: Groups) -> Groups {
        if let Some(i) = self.0.iter().position(|(key, _)| key == scope) {
            if next.named.is_empty() {
                return self.0.remove(i).1;
            }
            return std::mem::replace(&mut self.0[i].1, next);
        }
        if !next.named.is_empty() {
            self.0.push((scope.clone(), next));
        }
        Groups::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Group {
    pub id: usize,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Groups {
    last_id: usize,
    pub named: Vec<Group>,
    // Unassigned is implicit. The same path can have at most one owner.
    assignments: BTreeMap<String, usize>,
}

#[derive(Clone, Debug)]
pub(crate) enum Subject {
    File(usize),
    Folder(PathBuf),
}

impl Subject {
    pub fn files(&self, review: &Review) -> Vec<usize> {
        match self {
            Self::File(file) => vec![*file],
            Self::Folder(dir) => review
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.path.starts_with(dir) && f.path != *dir)
                .map(|(i, _)| i)
                .collect(),
        }
    }
}

impl Groups {
    pub fn create(&mut self, name: &str) -> Result<usize> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && !name.contains(char::is_control) && name.chars().count() <= 100,
            "Enter a group name of 1 to 100 characters on one line."
        );
        ensure!(
            !name.eq_ignore_ascii_case(UNASSIGNED_NAME)
                && !self.named.iter().any(|g| g.name.eq_ignore_ascii_case(name)),
            "That group name is already in use."
        );
        self.last_id = self
            .last_id
            .checked_add(1)
            .context("No group IDs available")?;
        self.named.push(Group {
            id: self.last_id,
            name: name.into(),
        });
        Ok(self.last_id)
    }

    /// Repair two lists for the same scope. IDs are local to each list.
    pub(crate) fn merge_recovered(&mut self, other: Groups) {
        self.last_id = self.last_id.max(other.last_id);
        let mut mapping = HashMap::new();
        for group in other.named {
            let id = if let Some(same) = self
                .named
                .iter()
                .find(|g| g.name.eq_ignore_ascii_case(&group.name))
            {
                same.id
            } else if self.named.iter().any(|g| g.id == group.id) {
                let Ok(id) = self.create(&group.name) else {
                    continue;
                };
                id
            } else {
                self.named.push(group.clone());
                group.id
            };
            mapping.insert(group.id, id);
        }
        for (path, id) in other.assignments {
            if let Some(mapped) = mapping.get(&id) {
                self.assignments.entry(path).or_insert(*mapped);
            }
        }
    }

    pub fn close_matching(&mut self, closes: impl Fn(usize) -> bool) {
        self.named.retain(|g| !closes(g.id));
        self.assignments.retain(|_, owner| !closes(*owner));
        if self.named.is_empty() {
            self.last_id = 0;
        }
    }

    pub fn assign(&mut self, review: &Review, change: Assignment<'_>) -> Result<()> {
        ensure!(
            self.named.iter().any(|group| group.id == change.to),
            "Unknown group {}",
            change.to
        );
        ensure!(!change.files.is_empty(), "No changed files selected");
        for &i in change.files {
            let f = review.files.get(i).context("Unknown changed file")?;
            self.assignments.insert(path_key(&f.path), change.to);
        }
        Ok(())
    }

    pub fn remove(&mut self, review: &Review, change: Removal<'_>) {
        for &i in change.files {
            let key = path_key(&review.files[i].path);
            if self.assignments.get(&key) == Some(&change.from) {
                self.assignments.remove(&key);
            }
        }
    }

    // Only use an old Git name when it has exactly one destination and
    // isn't also a current path. A copy must not inherit the original's group.
    pub fn reconcile(&mut self, review: &Review) -> bool {
        if self.assignments.is_empty() || !review.files.iter().any(|file| file.status == 'R') {
            return false;
        }
        let mut origins = HashMap::new();
        let mut paths = HashSet::new();
        for file in &review.files {
            paths.insert(&file.path);
            if file.status == 'R' {
                *origins.entry(&file.before).or_insert(0) += 1;
            }
        }
        // Any revision can omit assigned paths. Only migrate confirmed renames,
        // consuming the old key so it cannot restore a later removal.
        let mut changed = false;
        for f in &review.files {
            if f.status == 'R'
                && !paths.contains(&f.before)
                && origins.get(&f.before) == Some(&1)
                && let Some(owner) = self.assignments.remove(&path_key(&f.before))
            {
                self.assignments.entry(path_key(&f.path)).or_insert(owner);
                changed = true;
            }
        }
        changed
    }

    pub fn membership(&self, review: &Review) -> Vec<usize> {
        if self.named.is_empty() {
            return Vec::new();
        }
        if self.assignments.is_empty() {
            return vec![UNASSIGNED; review.files.len()];
        }
        review
            .files
            .iter()
            .map(|f| {
                self.assignments
                    .get(&path_key(&f.path))
                    .copied()
                    .unwrap_or(UNASSIGNED)
            })
            .collect()
    }
}

pub(crate) struct Assignment<'a> {
    pub files: &'a [usize],
    pub to: usize,
}

pub(crate) struct Removal<'a> {
    pub files: &'a [usize],
    pub from: usize,
}

// JSON accepts exact Git paths or the opaque file indices returned by the
// matching review. Indices also work for paths that are not UTF-8.
#[derive(Deserialize, Debug)]
#[serde(untagged)]
enum FileRef {
    Id(usize),
    Path(String),
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct GroupPlan {
    groups: Vec<Allocation>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Allocation {
    name: Option<String>,
    id: Option<usize>,
    files: Vec<FileRef>,
}

impl GroupPlan {
    pub(crate) fn apply(self, review: &Review, existing: &Groups) -> Result<Groups> {
        ensure!(!self.groups.is_empty(), "Expected a nonempty groups array");
        let lookup: HashMap<_, _> = review
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, file)| Some((file.path.to_str()?, i)))
            .collect();
        let mut next = existing.clone();
        let mut seen = HashSet::new();
        let mut destinations = HashSet::new();
        for group in self.groups {
            let to = match (group.name, group.id) {
                (Some(name), None) => next.create(&name)?,
                (None, Some(id)) if existing.named.iter().any(|g| g.id == id) => id,
                _ => anyhow::bail!("Specify a new group name or an existing group ID"),
            };
            ensure!(destinations.insert(to), "Duplicate destination group");
            let mut files = Vec::new();
            for file in group.files {
                let i = match file {
                    FileRef::Id(i) => i,
                    FileRef::Path(path) => *lookup
                        .get(path.as_str())
                        .with_context(|| format!("Unknown file {path}"))?,
                };
                ensure!(seen.insert(i), "File {i} appears more than once");
                files.push(i);
            }
            next.assign(review, Assignment { files: &files, to })?;
        }
        Ok(next)
    }
}
